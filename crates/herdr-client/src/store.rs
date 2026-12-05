use crate::client::{CoreEvent, HerdrClient};
use crate::enricher::{AgentContext, extract_context};
use crate::git::{RepoSummary, inspect_repo};
use crate::summarizer::RollingSummarizer;
use crate::types::{AgentState, CoreInfo, MachineView, Status, Terminal};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Connecting,
    Connected { core_name: String, version: String },
    Disconnected { error: String },
}

/// One grouped project (a Git repository with optional linked worktrees, or a folder workspace).
#[derive(Debug, Clone)]
pub struct ProjectGroup {
    pub id: String,
    pub name: String,
    pub machine: Option<String>,
    pub folder: String,
    pub branch: Option<String>,
    pub is_worktree: bool,
    pub parent_repo: Option<String>,
    pub total_add: usize,
    pub total_del: usize,
    pub dirty_files: usize,
    pub terminal_addresses: Vec<String>,
}

/// Complete, immutable point-in-time snapshot pushed from the Tokio backend into GPUI.
#[derive(Debug, Clone)]
pub struct WorkspaceSnapshot {
    pub connection: ConnectionState,
    pub core: Option<CoreInfo>,
    pub terminals: HashMap<String, Terminal>,
    pub machines: Vec<MachineView>,
    pub contexts: HashMap<String, AgentContext>,
    pub repos: HashMap<String, RepoSummary>, // normalized cwd -> RepoSummary
    pub projects: Vec<ProjectGroup>,
    pub needs_you: Vec<String>,
    pub ready_for_review: Vec<String>,
    pub working: Vec<String>,
    pub revision: u64,
}

impl Default for WorkspaceSnapshot {
    fn default() -> Self {
        Self {
            connection: ConnectionState::Connecting,
            core: None,
            terminals: HashMap::new(),
            machines: Vec::new(),
            contexts: HashMap::new(),
            repos: HashMap::new(),
            projects: Vec::new(),
            needs_you: Vec::new(),
            ready_for_review: Vec::new(),
            working: Vec::new(),
            revision: 0,
        }
    }
}

/// Commands the GPUI thread can send to the live background worker without blocking UI frames.
#[derive(Debug)]
pub enum StoreCommand {
    SendPrompt {
        terminal: String,
        text: String,
        force: bool,
    },
    SendKeys {
        terminal: String,
        keys: Vec<String>,
    },
    Interrupt {
        terminal: String,
    },
    MarkSeen {
        terminal: String,
        turn: u64,
    },
    TogglePin {
        terminal: String,
        pinned: bool,
    },
    RefreshContext {
        terminal: String,
    },
    RefreshRepo {
        cwd: String,
        machine: Option<String>,
    },
    RunAgent {
        argv: Vec<String>,
        cwd: Option<String>,
        machine: Option<String>,
        name: Option<String>,
    },
    KillTerminal {
        terminal: String,
    },
}

/// Handle owned by the GPUI app to observe snapshots, dispatch commands, and grab a live `HerdrClient`
/// for direct operations (like `terminal.attach` or on-demand diff loading).
#[derive(Clone)]
pub struct WorkspaceHandle {
    pub snapshot_rx: watch::Receiver<Arc<WorkspaceSnapshot>>,
    pub cmd_tx: mpsc::UnboundedSender<StoreCommand>,
    pub client_rx: watch::Receiver<Option<HerdrClient>>,
}

impl WorkspaceHandle {
    pub fn snapshot(&self) -> Arc<WorkspaceSnapshot> {
        self.snapshot_rx.borrow().clone()
    }

    pub fn client(&self) -> Option<HerdrClient> {
        self.client_rx.borrow().clone()
    }

    pub fn send(&self, cmd: StoreCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn norm_cwd(cwd: &str) -> String {
    cwd.trim().replace('\\', "/").trim_end_matches('/').to_string()
}

/// Spawns the live background `herdr-core` synchronization loop on the given Tokio runtime handle.
pub fn spawn_workspace_store(rt: &tokio::runtime::Handle) -> WorkspaceHandle {
    let (snap_tx, snap_rx) = watch::channel(Arc::new(WorkspaceSnapshot::default()));
    let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<StoreCommand>();
    let (client_tx, client_rx) = watch::channel::<Option<HerdrClient>>(None);

    rt.spawn(async move {
        let mut state = StoreState::default();
        let summarizer = RollingSummarizer::from_env();
        let (enrich_tx, mut enrich_rx) = mpsc::unbounded_channel::<(String, AgentContext)>();
        let (repo_tx, mut repo_rx) = mpsc::unbounded_channel::<(String, RepoSummary)>();
        let mut backoff = Duration::from_millis(500);

        loop {
            state.connection = ConnectionState::Connecting;
            publish(&mut state, &snap_tx);

            let client = match HerdrClient::connect().await {
                Ok(c) => {
                    backoff = Duration::from_millis(500);
                    c
                }
                Err(err) => {
                    warn!("herdr-core connect failed: {err}");
                    state.connection = ConnectionState::Disconnected {
                        error: err.to_string(),
                    };
                    let _ = client_tx.send(None);
                    publish(&mut state, &snap_tx);
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(10));
                    continue;
                }
            };

            let hello = client.hello().clone();
            info!("herdr-core connected: {} ({})", hello.core.name, hello.version);
            state.core = Some(hello.core.clone());
            state.connection = ConnectionState::Connected {
                core_name: hello.core.name.clone(),
                version: hello.version.clone(),
            };
            let _ = client_tx.send(Some(client.clone()));

            // Initial list + machines
            if let Ok(list) = client.terminal_list(true).await {
                state.terminals.clear();
                for t in list.terminals {
                    state.terminals.insert(t.address.clone(), t);
                }
                state.machines = list.machines;
            }

            let mut sub = match client.events_subscribe(Vec::new()).await {
                Ok((init, stream)) => {
                    for t in init.terminals {
                        state.terminals.insert(t.address.clone(), t);
                    }
                    stream
                }
                Err(err) => {
                    warn!("events.subscribe failed: {err}");
                    state.connection = ConnectionState::Disconnected {
                        error: err.to_string(),
                    };
                    publish(&mut state, &snap_tx);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
            };

            publish(&mut state, &snap_tx);

            // Seed context snippets for live agents (prioritizing blocked/error/done)
            // and git summaries for unique live directories.
            seed_enrichment(&client, &state.terminals, &state.repos, &summarizer, &enrich_tx, &repo_tx);

            let mut git_tick = tokio::time::interval(Duration::from_secs(25));
            git_tick.tick().await; // consume immediate first tick

            let mut resync_tick = tokio::time::interval(Duration::from_secs(15));
            resync_tick.tick().await;

            loop {
                tokio::select! {
                    maybe_ev = sub.next_event() => {
                        match maybe_ev {
                            Some(CoreEvent::Fact { raw, .. }) => {
                                if let Some(addr) = apply_event(&mut state, &raw) {
                                    // Trigger immediate refresh of full terminal record & context snippet
                                    // when status/turn changes, so we never drift from core truth.
                                    let c = client.clone();
                                    let etx = enrich_tx.clone();
                                    let term_clone = state.terminals.get(&addr).cloned();
                                    if let Some(term) = term_clone {
                                        let st = term.effective_state();
                                        if st.needs_attention() || st.is_ready_for_review() || st == AgentState::DoneRead {
                                            let repo_hint = repo_hint_for(&state.repos, &term);
                                            spawn_context_read(c, term, summarizer.clone(), repo_hint, etx);
                                        }
                                    }
                                    publish(&mut state, &snap_tx);
                                }
                            }
                            Some(CoreEvent::Missed { terminals, .. }) => {
                                state.terminals.clear();
                                for t in terminals {
                                    state.terminals.insert(t.address.clone(), t);
                                }
                                publish(&mut state, &snap_tx);
                                seed_enrichment(&client, &state.terminals, &state.repos, &summarizer, &enrich_tx, &repo_tx);
                            }
                            Some(CoreEvent::Heartbeat { .. }) => {}
                            Some(CoreEvent::Closed { reason }) => {
                                warn!("herdr-core event stream closed: {:?}", reason);
                                break;
                            }
                            None => {
                                warn!("herdr-core event stream ended");
                                break;
                            }
                        }
                    }
                    Some((addr, ctx)) = enrich_rx.recv() => {
                        state.contexts.insert(addr, ctx);
                        publish(&mut state, &snap_tx);
                    }
                    Some((cwd_key, summary)) = repo_rx.recv() => {
                        state.repos.insert(cwd_key, summary);
                        publish(&mut state, &snap_tx);
                    }
                    Some(cmd) = cmd_rx.recv() => {
                        handle_command(&client, &mut state, cmd, &summarizer, &enrich_tx, &repo_tx, &snap_tx);
                    }
                    _ = resync_tick.tick() => {
                        if let Ok(list) = client.terminal_list(true).await {
                            let mut changed = false;
                            let mut newly_interesting = Vec::new();
                            for t in list.terminals {
                                let prev_turn = state.terminals.get(&t.address).map(|p| (p.turn, p.status.clone(), p.labels.clone(), p.state.clone()));
                                let next_sig = (t.turn, t.status.clone(), t.labels.clone(), t.state.clone());
                                if prev_turn.as_ref() != Some(&next_sig) {
                                    changed = true;
                                    let st = t.effective_state();
                                    if st.needs_attention() || st.is_ready_for_review() {
                                        newly_interesting.push(t.clone());
                                    }
                                }
                                state.terminals.insert(t.address.clone(), t);
                            }
                            state.machines = list.machines;
                            if changed {
                                publish(&mut state, &snap_tx);
                            }
                            for t in newly_interesting {
                                let repo_hint = repo_hint_for(&state.repos, &t);
                                spawn_context_read(client.clone(), t, summarizer.clone(), repo_hint, enrich_tx.clone());
                            }
                        }
                    }
                    _ = git_tick.tick() => {
                        refresh_unique_repos(&client, &state.terminals, &repo_tx);
                    }
                }
            }

            let _ = client_tx.send(None);
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
    });

    WorkspaceHandle {
        snapshot_rx: snap_rx,
        cmd_tx,
        client_rx,
    }
}

#[derive(Default)]
struct StoreState {
    connection: ConnectionStateDefault,
    core: Option<CoreInfo>,
    terminals: HashMap<String, Terminal>,
    machines: Vec<MachineView>,
    contexts: HashMap<String, AgentContext>,
    repos: HashMap<String, RepoSummary>,
    revision: u64,
}

type ConnectionStateDefault = ConnectionState;

impl Default for ConnectionState {
    fn default() -> Self {
        Self::Connecting
    }
}

fn repo_hint_for(repos: &HashMap<String, RepoSummary>, term: &Terminal) -> Option<String> {
    let cwd = norm_cwd(term.live_cwd());
    repos.get(&cwd).map(|r| {
        format!(
            "{} on {} (+{} -{}, {} files)",
            r.repo_name,
            r.branch,
            r.total_add,
            r.total_del,
            r.changed_files.len()
        )
    })
}

fn spawn_context_read(
    client: HerdrClient,
    term: Terminal,
    summarizer: RollingSummarizer,
    repo_hint: Option<String>,
    tx: mpsc::UnboundedSender<(String, AgentContext)>,
) {
    tokio::spawn(async move {
        if let Ok(res) = client.terminal_read(&term.address, 60).await {
            let mut ctx = extract_context(&term, &res.text, now_ms());
            let _ = tx.send((term.address.clone(), ctx.clone()));

            // Asynchronous Tier-1 micro-API upgrade (only when configured & agent is interesting)
            let st = term.effective_state();
            if summarizer.is_enabled()
                && (st.needs_attention() || st.is_ready_for_review() || st == AgentState::Working)
                && let Some(upd) = summarizer.summarize(&term, &ctx, repo_hint.as_deref()).await
            {
                ctx.headline = upd.headline;
                ctx.summary = upd.summary;
                ctx.summary_provider = Some(upd.provider.to_string());
                let _ = tx.send((term.address.clone(), ctx));
            }
        }
    });
}

fn seed_enrichment(
    client: &HerdrClient,
    terminals: &HashMap<String, Terminal>,
    repos: &HashMap<String, RepoSummary>,
    summarizer: &RollingSummarizer,
    enrich_tx: &mpsc::UnboundedSender<(String, AgentContext)>,
    repo_tx: &mpsc::UnboundedSender<(String, RepoSummary)>,
) {
    let mut targets: Vec<(Terminal, Option<String>)> = terminals
        .values()
        .filter(|t| t.is_live() && t.is_agent())
        .map(|t| (t.clone(), repo_hint_for(repos, t)))
        .collect();
    targets.sort_by_key(|(t, _)| t.effective_state().priority_rank());

    // Bounded concurrency so 35 terminals don't spike the daemon on launch
    let client_c = client.clone();
    let etx = enrich_tx.clone();
    let summ = summarizer.clone();
    tokio::spawn(async move {
        for (term, repo_hint) in targets.into_iter().take(24) {
            if let Ok(res) = client_c.terminal_read(&term.address, 60).await {
                let mut ctx = extract_context(&term, &res.text, now_ms());
                let _ = etx.send((term.address.clone(), ctx.clone()));

                let st = term.effective_state();
                if summ.is_enabled()
                    && (st.needs_attention() || st.is_ready_for_review())
                    && let Some(upd) = summ.summarize(&term, &ctx, repo_hint.as_deref()).await
                {
                    ctx.headline = upd.headline;
                    ctx.summary = upd.summary;
                    ctx.summary_provider = Some(upd.provider.to_string());
                    let _ = etx.send((term.address.clone(), ctx));
                }
            }
        }
    });

    refresh_unique_repos(client, terminals, repo_tx);
}

fn refresh_unique_repos(
    client: &HerdrClient,
    terminals: &HashMap<String, Terminal>,
    repo_tx: &mpsc::UnboundedSender<(String, RepoSummary)>,
) {
    let mut seen: HashMap<(Option<String>, String), ()> = HashMap::new();
    for t in terminals.values().filter(|t| t.is_live()) {
        let cwd = norm_cwd(t.live_cwd());
        if cwd.is_empty() {
            continue;
        }
        seen.insert((t.machine().map(str::to_string), cwd), ());
    }
    let items: Vec<(Option<String>, String)> = seen.into_keys().collect();
    let client_c = client.clone();
    let rtx = repo_tx.clone();
    tokio::spawn(async move {
        for (machine, cwd) in items {
            if let Ok(Some(summary)) = inspect_repo(&client_c, &cwd, machine.as_deref()).await {
                let _ = rtx.send((cwd, summary));
            }
        }
    });
}

fn handle_command(
    client: &HerdrClient,
    state: &mut StoreState,
    cmd: StoreCommand,
    summarizer: &RollingSummarizer,
    enrich_tx: &mpsc::UnboundedSender<(String, AgentContext)>,
    repo_tx: &mpsc::UnboundedSender<(String, RepoSummary)>,
    snap_tx: &watch::Sender<Arc<WorkspaceSnapshot>>,
) {
    let c = client.clone();
    match cmd {
        StoreCommand::SendPrompt {
            terminal,
            text,
            force,
        } => {
            tokio::spawn(async move {
                if let Err(e) = c.terminal_send(&terminal, &text, force).await {
                    warn!("terminal.send failed for {terminal}: {e}");
                }
            });
        }
        StoreCommand::SendKeys { terminal, keys } => {
            let term_snap = state.terminals.get(&terminal).cloned();
            let repo_hint = term_snap.as_ref().and_then(|t| repo_hint_for(&state.repos, t));
            let etx = enrich_tx.clone();
            let summ = summarizer.clone();
            tokio::spawn(async move {
                if let Err(e) = c.terminal_keys(&terminal, keys).await {
                    warn!("terminal.keys failed for {terminal}: {e}");
                } else if let Some(t) = term_snap {
                    tokio::time::sleep(Duration::from_millis(350)).await;
                    if let Ok(fresh) = c.terminal_get(&terminal).await {
                        spawn_context_read(c, fresh, summ, repo_hint, etx);
                    } else {
                        spawn_context_read(c, t, summ, repo_hint, etx);
                    }
                }
            });
        }
        StoreCommand::Interrupt { terminal } => {
            tokio::spawn(async move {
                if let Err(e) = c.terminal_interrupt(&terminal).await {
                    warn!("terminal.interrupt failed for {terminal}: {e}");
                }
            });
        }
        StoreCommand::MarkSeen { terminal, turn } => {
            // Optimistically update local label so the inbox clears immediately.
            if let Some(t) = state.terminals.get_mut(&terminal) {
                t.labels.insert("herdr.seen".into(), turn.to_string());
                publish(state, snap_tx);
            }
            tokio::spawn(async move {
                let mut labels = HashMap::new();
                labels.insert("herdr.seen".into(), turn.to_string());
                if let Err(e) = c.terminal_label(&terminal, labels).await {
                    warn!("terminal.label herdr.seen failed for {terminal}: {e}");
                }
            });
        }
        StoreCommand::TogglePin { terminal, pinned } => {
            if let Some(t) = state.terminals.get_mut(&terminal) {
                if pinned {
                    t.labels.insert("herdr.pinned".into(), "1".into());
                } else {
                    t.labels.remove("herdr.pinned");
                }
                publish(state, snap_tx);
            }
            tokio::spawn(async move {
                let mut labels = HashMap::new();
                labels.insert(
                    "herdr.pinned".into(),
                    if pinned { "1".into() } else { "".into() },
                );
                if let Err(e) = c.terminal_label(&terminal, labels).await {
                    warn!("terminal.label herdr.pinned failed for {terminal}: {e}");
                }
            });
        }
        StoreCommand::RefreshContext { terminal } => {
            if let Some(term) = state.terminals.get(&terminal).cloned() {
                let repo_hint = repo_hint_for(&state.repos, &term);
                spawn_context_read(c, term, summarizer.clone(), repo_hint, enrich_tx.clone());
            }
        }
        StoreCommand::RefreshRepo { cwd, machine } => {
            let norm = norm_cwd(&cwd);
            let rtx = repo_tx.clone();
            tokio::spawn(async move {
                if let Ok(Some(summary)) = inspect_repo(&c, &norm, machine.as_deref()).await {
                    let _ = rtx.send((norm, summary));
                }
            });
        }
        StoreCommand::RunAgent {
            argv,
            cwd,
            machine,
            name,
        } => {
            tokio::spawn(async move {
                if let Err(e) = c
                    .terminal_run(
                        argv,
                        cwd.as_deref(),
                        machine.as_deref(),
                        name.as_deref(),
                        HashMap::new(),
                    )
                    .await
                {
                    warn!("terminal.run failed: {e}");
                }
            });
        }
        StoreCommand::KillTerminal { terminal } => {
            tokio::spawn(async move {
                if let Err(e) = c.terminal_kill(&terminal).await {
                    warn!("terminal.kill failed for {terminal}: {e}");
                }
            });
        }
    }
}

/// Apply an incoming `events.subscribe` fact JSON payload to local state.
/// Returns the affected terminal address if a terminal record changed.
fn apply_event(state: &mut StoreState, raw: &Value) -> Option<String> {
    let kind = raw
        .get("type")
        .or_else(|| raw.get("event"))
        .or_else(|| raw.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let addr = raw
        .get("terminal")
        .and_then(|v| {
            v.as_str()
                .map(str::to_string)
                .or_else(|| v.get("address").and_then(Value::as_str).map(str::to_string))
        })
        .or_else(|| raw.get("address").and_then(Value::as_str).map(str::to_string))?;

    debug!(event = kind, terminal = %addr, "herdr-core fact event");

    // If a full terminal object is embedded, accept it directly.
    if let Some(term_val) = raw.get("terminal").filter(|v| v.is_object())
        && let Ok(term) = serde_json::from_value::<Terminal>(term_val.clone())
    {
        state.terminals.insert(term.address.clone(), term);
        return Some(addr);
    }
    if let Some(data_val) = raw.get("data").filter(|v| v.is_object())
        && kind == "created"
        && let Ok(term) = serde_json::from_value::<Terminal>(data_val.clone())
    {
        state.terminals.insert(term.address.clone(), term);
        return Some(addr);
    }

    match kind {
        "removed" => {
            state.terminals.remove(&addr);
            state.contexts.remove(&addr);
            return Some(addr);
        }
        "finished" => {
            if let Some(t) = state.terminals.get_mut(&addr) {
                t.state = "finished".into();
                if let Some(code) = raw
                    .get("exit_code")
                    .or_else(|| raw.pointer("/data/exit_code"))
                    .and_then(Value::as_i64)
                {
                    t.exit_code = Some(code as i32);
                }
                return Some(addr);
            }
        }
        "status" => {
            if let Some(t) = state.terminals.get_mut(&addr) {
                let status_val = raw
                    .get("status")
                    .or_else(|| raw.pointer("/data/status"))
                    .or_else(|| raw.get("data"));
                if let Some(sv) = status_val {
                    if let Ok(st) = serde_json::from_value::<Status>(sv.clone()) {
                        t.status = Some(st);
                        t.reported = true;
                    } else if let Some(s) = sv.as_str() {
                        let existing_app = t
                            .status
                            .as_ref()
                            .map(|st| st.app.clone())
                            .unwrap_or_default();
                        t.status = Some(Status {
                            state: s.to_string(),
                            app: raw
                                .pointer("/data/app")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or(existing_app),
                            kind: raw
                                .pointer("/data/kind")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            msg: raw
                                .pointer("/data/msg")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            title: raw
                                .pointer("/data/title")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            progress: raw
                                .pointer("/data/progress")
                                .and_then(Value::as_u64)
                                .map(|p| p as u8),
                        });
                        t.reported = true;
                    }
                    t.status_ms = Some(now_ms());
                }
                return Some(addr);
            }
        }
        "turn" => {
            if let Some(t) = state.terminals.get_mut(&addr)
                && let Some(turn) = raw
                    .get("turn")
                    .or_else(|| raw.pointer("/data/turn"))
                    .and_then(Value::as_u64)
            {
                t.turn = turn;
                return Some(addr);
            }
        }
        "title" => {
            if let Some(t) = state.terminals.get_mut(&addr)
                && let Some(title) = raw
                    .get("title")
                    .or_else(|| raw.pointer("/data/title"))
                    .and_then(Value::as_str)
            {
                t.title = title.to_string();
                return Some(addr);
            }
        }
        "labels" => {
            if let Some(t) = state.terminals.get_mut(&addr)
                && let Some(obj) = raw
                    .get("labels")
                    .or_else(|| raw.pointer("/data/labels"))
                    .and_then(Value::as_object)
            {
                for (k, v) in obj {
                    match v.as_str() {
                        Some("") | None => {
                            t.labels.remove(k);
                        }
                        Some(s) => {
                            t.labels.insert(k.clone(), s.to_string());
                        }
                    }
                }
                return Some(addr);
            }
        }
        _ => {}
    }

    Some(addr)
}

fn publish(state: &mut StoreState, snap_tx: &watch::Sender<Arc<WorkspaceSnapshot>>) {
    state.revision += 1;

    // Build attention queues (root live agents prioritized across ALL projects)
    let mut live_list: Vec<&Terminal> = state
        .terminals
        .values()
        .filter(|t| t.is_live())
        .collect();
    live_list.sort_by(|a, b| {
        b.is_pinned()
            .cmp(&a.is_pinned())
            .then_with(|| {
                a.effective_state()
                    .priority_rank()
                    .cmp(&b.effective_state().priority_rank())
            })
            .then_with(|| b.status_ms.unwrap_or(0).cmp(&a.status_ms.unwrap_or(0)))
            .then_with(|| a.address.cmp(&b.address))
    });

    let mut needs_you = Vec::new();
    let mut ready_for_review = Vec::new();
    let mut working = Vec::new();

    for t in &live_list {
        let st = t.effective_state();
        if st.needs_attention() {
            needs_you.push(t.address.clone());
        } else if st.is_ready_for_review() {
            ready_for_review.push(t.address.clone());
        } else if st == AgentState::Working {
            working.push(t.address.clone());
        }
    }

    // Group live terminals into Projects (by Git repo root when known, else normalized cwd)
    let mut groups: BTreeMap<String, ProjectGroup> = BTreeMap::new();
    for t in &live_list {
        let cwd = norm_cwd(t.live_cwd());
        let machine = t.machine().map(str::to_string);
        let repo = state.repos.get(&cwd);
        let group_folder = repo
            .map(|r| r.toplevel.clone())
            .unwrap_or_else(|| cwd.clone());
        let key = format!(
            "{}::{}",
            machine.as_deref().unwrap_or("local"),
            group_folder.to_ascii_lowercase()
        );
        let entry = groups.entry(key.clone()).or_insert_with(|| {
            let name = repo
                .map(|r| {
                    if r.is_worktree {
                        format!("{} ({})", r.repo_name, r.branch)
                    } else {
                        r.repo_name.clone()
                    }
                })
                .unwrap_or_else(|| t.project_name());
            ProjectGroup {
                id: key,
                name,
                machine: machine.clone(),
                folder: group_folder,
                branch: repo.map(|r| r.branch.clone()),
                is_worktree: repo.map(|r| r.is_worktree).unwrap_or(false),
                parent_repo: repo
                    .filter(|r| r.is_worktree)
                    .map(|r| r.repo_name.clone()),
                total_add: repo.map(|r| r.total_add).unwrap_or(0),
                total_del: repo.map(|r| r.total_del).unwrap_or(0),
                dirty_files: repo.map(|r| r.changed_files.len()).unwrap_or(0),
                terminal_addresses: Vec::new(),
            }
        });
        entry.terminal_addresses.push(t.address.clone());
    }

    let mut projects: Vec<ProjectGroup> = groups.into_values().collect();
    // Sort projects so those with blocked/ready/working agents float naturally to top,
    // keeping worktrees grouped right next to their main repo.
    projects.sort_by(|a, b| {
        let rank_of = |g: &ProjectGroup| -> u8 {
            g.terminal_addresses
                .iter()
                .filter_map(|addr| state.terminals.get(addr))
                .map(|t| t.effective_state().priority_rank())
                .min()
                .unwrap_or(9)
        };
        rank_of(a)
            .cmp(&rank_of(b))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let snapshot = Arc::new(WorkspaceSnapshot {
        connection: state.connection.clone(),
        core: state.core.clone(),
        terminals: state.terminals.clone(),
        machines: state.machines.clone(),
        contexts: state.contexts.clone(),
        repos: state.repos.clone(),
        projects,
        needs_you,
        ready_for_review,
        working,
        revision: state.revision,
    });
    let _ = snap_tx.send(snapshot);
}
