use crate::diff_panel::{DiffPanelEvent, DiffPanelView, InspectorTab};
use crate::palette::{PaletteAction, PaletteView};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use ascii_engine::{
    AgentClicked, AsciiStageView, CompanionClicked, CompanionKind, PondMetrics, SceneAgent,
    SceneKind,
};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Render, Rgba, SharedString, Window,
    div, linear_color_stop, linear_gradient, prelude::*, px,
};
use herdr_client::{
    ActionEmphasis, AgentState, ConnectionState, QuickAction, StoreCommand, Terminal,
    WorkspaceHandle, WorkspaceSnapshot,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use term_view::TerminalView;
use voice::{SpeechPriority, SpeechRole, VoiceController, VoiceEvent, VoiceIntent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetTab {
    Terminal,
    Changes,
    PullRequests,
    Worktrees,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortraitNavMode {
    SlimRibbon,
    TopTray,
}

impl PortraitNavMode {
    fn next(self) -> Self {
        match self {
            Self::SlimRibbon => Self::TopTray,
            Self::TopTray => Self::SlimRibbon,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PortraitInspectorMode {
    PeekBottom,
    FloatingCard,
    TopSheet,
}

impl PortraitInspectorMode {
    fn next(self) -> Self {
        match self {
            Self::PeekBottom => Self::FloatingCard,
            Self::FloatingCard => Self::TopSheet,
            Self::TopSheet => Self::PeekBottom,
        }
    }
}

pub struct ShoalWorkspace {
    focus_handle: FocusHandle,
    store: WorkspaceHandle,
    snapshot: Arc<WorkspaceSnapshot>,
    voice: Arc<VoiceController>,
    voice_note: Option<String>,
    /// Tracks `(turn, state)` already announced via calm Auto-Speak so briefings never repeat.
    spoken_turns: HashMap<String, (u64, AgentState)>,
    /// `None` = All ponds, `Some(project_name)` = scoped cleanly to one project pond.
    project_filter: Option<String>,
    /// Hidden by default so the koi pond fills the window.
    sidebar_open: bool,
    show_shells: bool,
    /// Opens cleanly on the right (landscape) or as a compact ~30% peek sheet (portrait).
    inspector_open: bool,
    /// `false` = compact slide-over / peek sheet, `true` = Full Focus view.
    inspector_full: bool,
    portrait_nav_mode: PortraitNavMode,
    portrait_insp_mode: PortraitInspectorMode,
    sheet_tab: SheetTab,
    show_project_menu: bool,
    show_spawn_menu: bool,
    show_palette: bool,
    pending_focus_chat: bool,
    selected: Option<String>,
    stage: Entity<AsciiStageView>,
    terminal_view: Entity<TerminalView>,
    diff_panel: Entity<DiffPanelView>,
    pond_composer: Entity<TextInput>,
    sheet_composer: Entity<TextInput>,
    palette: Entity<PaletteView>,
    last_revision: u64,
}

impl ShoalWorkspace {
    pub fn new(
        rt: tokio::runtime::Handle,
        store: WorkspaceHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let initial_snap = store.snapshot();
        let voice = Arc::new(VoiceController::new(rt.clone()));

        let stage = cx.new(|_| AsciiStageView::new(SceneKind::Koi, Theme::scene_palette()));
        cx.subscribe(&stage, |this, _, ev: &AgentClicked, cx| {
            this.voice_note = None;
            this.open_agent(ev.address.clone(), cx);
        })
        .detach();
        cx.subscribe(&stage, |this, _, ev: &CompanionClicked, cx| {
            this.handle_companion_clicked(ev.kind, cx);
        })
        .detach();

        let terminal_view = cx.new(|cx| {
            let mut tv = TerminalView::new(rt.clone(), cx);
            tv.set_theme(Theme::term_theme(), cx);
            tv
        });
        let diff_panel = cx.new(|cx| DiffPanelView::new(rt.clone(), cx));
        cx.subscribe(&diff_panel, |this, _, ev: &DiffPanelEvent, cx| match ev {
            DiffPanelEvent::SpawnInWorktree { folder, machine } => {
                this.store.send(StoreCommand::RunAgent {
                    argv: vec!["claude".into()],
                    cwd: Some(folder.clone()),
                    machine: machine.clone(),
                    name: None,
                });
                cx.notify();
            }
            DiffPanelEvent::RepoMutated { cwd, machine } => {
                this.store.send(StoreCommand::RefreshRepo {
                    cwd: cwd.clone(),
                    machine: machine.clone(),
                });
            }
        })
        .detach();

        let pond_composer = cx.new(|cx| {
            TextInput::new("Message this koi or click mic to speak…", cx).borderless()
        });
        cx.subscribe(&pond_composer, |this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Submit(text) = ev {
                this.submit_prompt(text.clone(), false, cx);
            }
        })
        .detach();

        let sheet_composer = cx.new(|cx| TextInput::new("Reply to agent…", cx).borderless());
        cx.subscribe(&sheet_composer, |this, _, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Submit(text) = ev {
                this.submit_prompt(text.clone(), true, cx);
            } else if matches!(ev, TextInputEvent::Escape) {
                this.inspector_open = false;
                this.inspector_full = false;
                this.sync_child_views(cx);
                cx.notify();
            }
        })
        .detach();

        let palette = cx.new(|cx| PaletteView::new(initial_snap.clone(), cx));
        cx.subscribe(&palette, |this, _, ev: &PaletteAction, cx| {
            this.handle_palette_action(ev.clone(), cx);
        })
        .detach();

        // Snapshot + Voice reactive polling loop
        let store_poll = store.clone();
        let voice_poll = Arc::clone(&voice);
        cx.spawn(async move |this, cx| {
            let mut last_rev = 0u64;
            let mut last_client_connected = false;
            let mut last_listening = false;
            let mut last_speaking = false;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(65))
                    .await;
                let snap = store_poll.snapshot();
                let client = store_poll.client();
                let connected = client.is_some();
                let mic_level = voice_poll.mic_level();
                let listening = voice_poll.is_listening();
                let speaking = voice_poll.is_speaking();
                let voice_events = voice_poll.drain_events();

                let snap_changed = snap.revision != last_rev || connected != last_client_connected;
                let voice_changed = listening != last_listening
                    || speaking != last_speaking
                    || !voice_events.is_empty()
                    || listening;

                if snap_changed || voice_changed {
                    last_rev = snap.revision;
                    last_client_connected = connected;
                    last_listening = listening;
                    last_speaking = speaking;
                    let ok = this
                        .update(cx, |view, cx| {
                            view.stage.update(cx, |st, _| st.set_voice_level(mic_level));
                            if snap_changed {
                                view.on_snapshot(snap, client, cx);
                            }
                            if !voice_events.is_empty() {
                                for ev in voice_events {
                                    view.handle_voice_event(ev, cx);
                                }
                            } else if voice_changed {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !ok {
                        break;
                    }
                }
            }
        })
        .detach();

        Self {
            focus_handle: cx.focus_handle(),
            store,
            snapshot: initial_snap,
            voice,
            voice_note: None,
            spoken_turns: HashMap::new(),
            project_filter: None,
            sidebar_open: false,
            show_shells: false,
            inspector_open: false,
            inspector_full: false,
            portrait_nav_mode: PortraitNavMode::SlimRibbon,
            portrait_insp_mode: PortraitInspectorMode::PeekBottom,
            sheet_tab: SheetTab::Terminal,
            show_project_menu: false,
            show_spawn_menu: false,
            show_palette: false,
            pending_focus_chat: false,
            selected: None,
            stage,
            terminal_view,
            diff_panel,
            pond_composer,
            sheet_composer,
            palette,
            last_revision: 0,
        }
    }

    fn on_snapshot(
        &mut self,
        snap: Arc<WorkspaceSnapshot>,
        client: Option<herdr_client::HerdrClient>,
        cx: &mut Context<Self>,
    ) {
        self.last_revision = snap.revision;
        self.snapshot = snap;
        self.diff_panel
            .update(cx, |panel, _| panel.set_client(client.clone()));

        if self
            .selected
            .as_ref()
            .is_none_or(|addr| !self.snapshot.terminals.contains_key(addr))
        {
            let first = self
                .snapshot
                .needs_you
                .first()
                .or_else(|| self.snapshot.ready_for_review.first())
                .or_else(|| self.snapshot.working.first())
                .cloned()
                .or_else(|| {
                    self.snapshot
                        .terminals
                        .values()
                        .filter(|t| t.is_live() && t.is_agent())
                        .min_by_key(|t| (t.effective_state().priority_rank(), t.address.clone()))
                        .map(|t| t.address.clone())
                })
                .or_else(|| {
                    self.snapshot
                        .terminals
                        .values()
                        .find(|t| t.is_live())
                        .map(|t| t.address.clone())
                });
            if let Some(addr) = first {
                if self.project_filter.is_none()
                    && let Some(t) = self.snapshot.terminals.get(&addr)
                {
                    self.project_filter = Some(t.project_name());
                }
                self.selected = Some(addr);
            }
        }

        // Calm Auto-Speak briefing when an agent newly enters Needs-You or Ready (with summary!)
        if self.voice.auto_speak() {
            for term in self.snapshot.terminals.values().filter(|t| t.is_live() && t.is_agent()) {
                let st = term.effective_state();
                if !st.needs_attention() && st != AgentState::DoneUnread {
                    continue;
                }
                let sig = (term.turn, st);
                if self.spoken_turns.get(&term.address) == Some(&sig) {
                    continue;
                }
                let Some(ctx) = self.snapshot.contexts.get(&term.address) else {
                    continue;
                };
                let text = if !ctx.summary.is_empty() {
                    ctx.summary.clone()
                } else {
                    ctx.headline.clone()
                };
                if text.is_empty() {
                    continue;
                }
                self.spoken_turns.insert(term.address.clone(), sig);
                let (prio, role) = if st.needs_attention() {
                    (SpeechPriority::Urgent, SpeechRole::Blocked)
                } else {
                    (SpeechPriority::Ready, SpeechRole::Ready)
                };
                let spoken = format!("{}: {}", term.display_name(), text);
                self.voice.speak_with_role(prio, role, spoken, true);
            }
        }

        self.sync_child_views(cx);
        cx.notify();
    }

    fn handle_voice_event(&mut self, ev: VoiceEvent, cx: &mut Context<Self>) {
        match ev {
            VoiceEvent::StatusNote(note) => {
                self.voice_note = Some(note);
            }
            VoiceEvent::TranscriptPreview(text) => {
                self.voice_note = Some(format!("Heard: “{text}”"));
            }
            VoiceEvent::Intent(intent) => match intent {
                VoiceIntent::Approve => {
                    if let Some(addr) = self.active_triage_address() {
                        let action = self.primary_action_for(&addr);
                        self.run_quick_action(&addr, action, cx);
                    }
                }
                VoiceIntent::Deny => {
                    if let Some(addr) = self.active_triage_address() {
                        let deny = self
                            .snapshot
                            .contexts
                            .get(&addr)
                            .and_then(|c| {
                                c.quick_actions.iter().find(|a| {
                                    matches!(
                                        a,
                                        QuickAction::Keys {
                                            emphasis: ActionEmphasis::Danger,
                                            ..
                                        } | QuickAction::Send {
                                            emphasis: ActionEmphasis::Danger,
                                            ..
                                        } | QuickAction::Interrupt { .. }
                                    )
                                })
                            })
                            .cloned()
                            .unwrap_or(QuickAction::Keys {
                                label: "Cancel".into(),
                                keys: vec!["esc".into()],
                                emphasis: ActionEmphasis::Danger,
                            });
                        self.run_quick_action(&addr, deny, cx);
                    }
                }
                VoiceIntent::NextAgent => self.step_selected(1, cx),
                VoiceIntent::PrevAgent => self.step_selected(-1, cx),
                VoiceIntent::OpenInspector => {
                    if let Some(addr) = self.selected.clone() {
                        self.open_agent(addr, cx);
                    }
                }
                VoiceIntent::OpenChanges => {
                    if let Some(addr) = self.selected.clone() {
                        self.open_agent(addr, cx);
                        self.set_sheet_tab(SheetTab::Changes, cx);
                    }
                }
                VoiceIntent::CloseInspector => {
                    self.inspector_open = false;
                    self.inspector_full = false;
                    self.sync_child_views(cx);
                }
                VoiceIntent::ReadSummary => self.speak_selected_summary(),
                VoiceIntent::ToggleMute => {
                    let on = self.voice.toggle_auto_speak();
                    self.voice_note = Some(if on {
                        format!("Auto-speak on ({})", self.voice.tts_label())
                    } else {
                        "Auto-speak muted".into()
                    });
                }
                VoiceIntent::Prompt(text) => {
                    self.submit_prompt(text, false, cx);
                }
            },
        }
        cx.notify();
    }

    fn active_triage_address(&self) -> Option<String> {
        self.selected
            .clone()
            .or_else(|| self.snapshot.needs_you.first().cloned())
            .or_else(|| self.snapshot.ready_for_review.first().cloned())
    }

    fn primary_action_for(&self, addr: &str) -> QuickAction {
        let is_blocked = self
            .snapshot
            .terminals
            .get(addr)
            .is_some_and(|t| t.effective_state().needs_attention());
        self.snapshot
            .contexts
            .get(addr)
            .and_then(|c| c.quick_actions.first().cloned())
            .unwrap_or_else(|| {
                if is_blocked {
                    QuickAction::Keys {
                        label: "Approve".into(),
                        keys: vec!["enter".into()],
                        emphasis: ActionEmphasis::Primary,
                    }
                } else {
                    QuickAction::MarkSeen {
                        label: "Mark Seen".into(),
                    }
                }
            })
    }

    fn speak_selected_summary(&mut self) {
        let Some(addr) = self.active_triage_address() else {
            return;
        };
        let Some(term) = self.snapshot.terminals.get(&addr) else {
            return;
        };
        let body = self
            .snapshot
            .contexts
            .get(&addr)
            .map(|c| {
                if !c.summary.is_empty() {
                    c.summary.clone()
                } else {
                    c.headline.clone()
                }
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{} is {}", term.display_name(), term.effective_state().label()));
        let spoken = format!("{}. {}", term.display_name(), body);
        let role = if term.effective_state().needs_attention() {
            SpeechRole::Blocked
        } else if term.effective_state() == AgentState::DoneUnread {
            SpeechRole::Ready
        } else {
            SpeechRole::Default
        };
        let (seal, vname) = self.voice.active_voice_badge();
        self.voice_note = Some(format!(
            "Speaking [{seal} {vname} · {}]…",
            self.voice.tts_label()
        ));
        self.voice.speak_now_manual_with_role(role, spoken);
    }

    fn visible_live_agents(&self) -> Vec<&Terminal> {
        let mut agents: Vec<&Terminal> = self
            .snapshot
            .terminals
            .values()
            .filter(|t| {
                t.is_live()
                    && (t.is_agent() || self.show_shells)
                    && self
                        .project_filter
                        .as_deref()
                        .is_none_or(|p| p == t.project_name())
            })
            .collect();
        agents.sort_by(|a, b| {
            a.effective_state()
                .priority_rank()
                .cmp(&b.effective_state().priority_rank())
                .then_with(|| b.is_pinned().cmp(&a.is_pinned()))
                .then_with(|| a.address.cmp(&b.address))
        });
        agents
    }

    fn step_selected(&mut self, delta: isize, cx: &mut Context<Self>) {
        let list: Vec<String> = self
            .visible_live_agents()
            .into_iter()
            .map(|t| t.address.clone())
            .collect();
        if list.is_empty() {
            return;
        }
        let cur_idx = self
            .selected
            .as_deref()
            .and_then(|cur| list.iter().position(|a| a == cur))
            .unwrap_or(0);
        let len = list.len() as isize;
        let next_idx = ((cur_idx as isize + delta).rem_euclid(len)) as usize;
        self.selected = Some(list[next_idx].clone());
        self.store.send(StoreCommand::RefreshContext {
            terminal: list[next_idx].clone(),
        });
        self.sync_child_views(cx);
        cx.notify();
    }

    fn open_agent(&mut self, address: String, cx: &mut Context<Self>) {
        self.selected = Some(address.clone());
        self.inspector_open = true;
        self.pending_focus_chat = true;
        self.show_project_menu = false;
        self.show_spawn_menu = false;
        if self.project_filter.is_some()
            && let Some(t) = self.snapshot.terminals.get(&address)
        {
            self.project_filter = Some(t.project_name());
        }
        self.store
            .send(StoreCommand::RefreshContext { terminal: address });
        self.sync_child_views(cx);
        cx.notify();
    }

    fn set_project_filter(&mut self, filter: Option<String>, cx: &mut Context<Self>) {
        self.project_filter = filter.clone();
        self.show_project_menu = false;
        if let Some(proj) = &filter {
            let in_proj = self
                .selected
                .as_ref()
                .and_then(|a| self.snapshot.terminals.get(a))
                .is_some_and(|t| t.project_name() == *proj);
            if !in_proj
                && let Some(next) = self
                    .snapshot
                    .terminals
                    .values()
                    .filter(|t| t.is_live() && t.project_name() == *proj)
                    .min_by_key(|t| {
                        (
                            !t.is_agent(),
                            t.effective_state().priority_rank(),
                            t.address.clone(),
                        )
                    })
                    .map(|t| t.address.clone())
            {
                self.selected = Some(next);
            }
        }
        self.sync_child_views(cx);
        cx.notify();
    }

    fn set_sheet_tab(&mut self, tab: SheetTab, cx: &mut Context<Self>) {
        self.sheet_tab = tab;
        match tab {
            SheetTab::Changes => self
                .diff_panel
                .update(cx, |dp, cx| dp.set_tab(InspectorTab::Changes, cx)),
            SheetTab::PullRequests => self
                .diff_panel
                .update(cx, |dp, cx| dp.set_tab(InspectorTab::PullRequests, cx)),
            SheetTab::Worktrees => self
                .diff_panel
                .update(cx, |dp, cx| dp.set_tab(InspectorTab::Worktrees, cx)),
            SheetTab::Terminal => {
                self.pending_focus_chat = true;
            }
        }
        self.sync_child_views(cx);
        cx.notify();
    }

    fn sync_child_views(&mut self, cx: &mut Context<Self>) {
        let sel_name = self
            .selected
            .as_ref()
            .and_then(|a| self.snapshot.terminals.get(a))
            .map(|t| t.display_name());

        let pond_ph = sel_name
            .as_ref()
            .map(|n| format!("Message {n} or click mic to speak…"))
            .unwrap_or_else(|| "Drop a task into the pond…".into());
        let sheet_ph = sel_name
            .as_ref()
            .map(|n| format!("Reply to {n}…"))
            .unwrap_or_else(|| "Reply…".into());

        self.pond_composer
            .update(cx, |inp, cx| inp.set_placeholder(pond_ph, cx));
        self.sheet_composer
            .update(cx, |inp, cx| inp.set_placeholder(sheet_ph, cx));

        if let Some(addr) = self.selected.clone()
            && let Some(term) = self.snapshot.terminals.get(&addr).cloned()
        {
            if self.inspector_open
                && self.sheet_tab == SheetTab::Terminal
                && term.is_live()
                && let Some(client) = self.store.client()
            {
                self.terminal_view
                    .update(cx, |tv, cx| tv.attach(client, addr.clone(), cx));
            }
            let cwd = term.live_cwd().to_string();
            let machine = term.machine().map(str::to_string);
            self.diff_panel
                .update(cx, |dp, cx| dp.set_target(cwd, machine, false, cx));
        }

        let mut scene_agents: Vec<SceneAgent> = self
            .snapshot
            .terminals
            .values()
            .filter(|t| t.is_live() && t.is_agent())
            .filter(|t| {
                self.project_filter
                    .as_deref()
                    .is_none_or(|p| p == t.project_name())
            })
            .map(|t| SceneAgent {
                address: t.address.clone(),
                label: t.display_name(),
                project: t.project_name(),
                app: t.app_name(),
                state: t.effective_state(),
                parent: t.parent.clone(),
                headline: self
                    .snapshot
                    .contexts
                    .get(&t.address)
                    .map(|c| c.headline.clone()),
                selected: self.selected.as_deref() == Some(t.address.as_str()),
                pinned: t.is_pinned(),
            })
            .collect();
        scene_agents.sort_by(|a, b| a.address.cmp(&b.address));

        let paused = self.inspector_open && self.inspector_full;
        let metrics = self.compute_pond_metrics(&scene_agents);
        self.stage.update(cx, |st, cx| {
            st.set_paused(paused, cx);
            st.set_metrics(metrics);
            st.sync_agents(scene_agents, cx);
        });
    }

    fn compute_pond_metrics(&self, scene_agents: &[SceneAgent]) -> PondMetrics {
        let mut m = PondMetrics {
            connected: matches!(self.snapshot.connection, ConnectionState::Connected { .. }),
            ..PondMetrics::default()
        };
        for a in scene_agents {
            if a.parent.is_some() {
                m.subagent_count += 1;
            }
            match a.state {
                AgentState::Blocked | AgentState::Error => m.needs_you_count += 1,
                AgentState::DoneUnread => m.ready_count += 1,
                AgentState::Working => m.working_count += 1,
                AgentState::DoneRead => m.done_count += 1,
                AgentState::Idle | AgentState::Shell | AgentState::Finished => m.idle_count += 1,
            }
        }

        let mut branches: HashSet<&str> = HashSet::new();
        for proj in &self.snapshot.projects {
            if self
                .project_filter
                .as_deref()
                .is_some_and(|pf| pf != proj.name)
            {
                continue;
            }
            m.dirty_files += proj.dirty_files;
            m.total_churn += proj.total_add + proj.total_del;
            if proj.is_worktree {
                m.worktree_count += 1;
            }
            if let Some(br) = proj.branch.as_deref()
                && !br.is_empty()
            {
                branches.insert(br);
            }
        }
        m.branch_count = branches.len();
        m
    }

    fn handle_companion_clicked(&mut self, kind: CompanionKind, cx: &mut Context<Self>) {
        let visible = self.visible_live_agents();
        let needs: Vec<String> = visible
            .iter()
            .filter(|t| t.effective_state().needs_attention())
            .map(|t| t.address.clone())
            .collect();
        let ready: Vec<String> = visible
            .iter()
            .filter(|t| t.effective_state() == AgentState::DoneUnread)
            .map(|t| t.address.clone())
            .collect();
        let working: Vec<String> = visible
            .iter()
            .filter(|t| t.effective_state() == AgentState::Working)
            .map(|t| t.address.clone())
            .collect();
        let done: Vec<String> = visible
            .iter()
            .filter(|t| t.effective_state() == AgentState::DoneRead)
            .map(|t| t.address.clone())
            .collect();

        match kind {
            CompanionKind::Wukong => {
                if !needs.is_empty() {
                    self.voice_note = None;
                    self.jump_next(&needs, cx);
                } else if !working.is_empty() {
                    self.voice_note = Some("Wukong · Scouting active koi".into());
                    self.jump_next(&working, cx);
                } else {
                    self.voice_note = Some("Wukong · All koi are clear".into());
                }
            }
            CompanionKind::Bajie => {
                if !ready.is_empty() {
                    self.voice_note = None;
                    self.jump_next(&ready, cx);
                } else {
                    self.voice_note =
                        Some("Bajie · Pond is calm — nothing awaiting review".into());
                }
            }
            CompanionKind::Sanzang => {
                let connected = matches!(self.snapshot.connection, ConnectionState::Connected { .. });
                let mut dirty = 0usize;
                for proj in &self.snapshot.projects {
                    if self
                        .project_filter
                        .as_deref()
                        .is_none_or(|pf| pf == proj.name)
                    {
                        dirty += proj.dirty_files;
                    }
                }
                let summary = if !connected {
                    "Sanzang · Waiting for herdr-core connection".to_string()
                } else {
                    format!(
                        "Sanzang · {} working · {} ready · {} blocked · {} changed files",
                        working.len(),
                        ready.len(),
                        needs.len(),
                        dirty
                    )
                };
                self.voice_note = Some(summary.clone());
                if self.voice.auto_speak() {
                    self.voice
                        .speak_now_manual_with_role(SpeechRole::Briefing, summary);
                }
            }
            CompanionKind::Wujing => {
                let target = self
                    .selected
                    .clone()
                    .or_else(|| visible.first().map(|t| t.address.clone()));
                if let Some(addr) = target {
                    if let Some(term) = self.snapshot.terminals.get(&addr) {
                        self.store.send(StoreCommand::RefreshRepo {
                            cwd: term.live_cwd().to_string(),
                            machine: term.machine().map(str::to_string),
                        });
                    }
                    self.voice_note = None;
                    self.open_agent(addr, cx);
                    self.set_sheet_tab(SheetTab::Changes, cx);
                } else {
                    self.voice_note = Some("Wujing · Working tree is quiet".into());
                }
            }
            CompanionKind::Horse => {
                let target = self
                    .selected
                    .clone()
                    .or_else(|| visible.first().map(|t| t.address.clone()));
                let has_worktrees = self.snapshot.projects.iter().any(|p| {
                    p.is_worktree
                        && self
                            .project_filter
                            .as_deref()
                            .is_none_or(|pf| pf == p.name)
                });
                if let Some(addr) = target {
                    if let Some(term) = self.snapshot.terminals.get(&addr) {
                        self.store.send(StoreCommand::RefreshRepo {
                            cwd: term.live_cwd().to_string(),
                            machine: term.machine().map(str::to_string),
                        });
                    }
                    self.voice_note = None;
                    self.open_agent(addr, cx);
                    self.set_sheet_tab(
                        if has_worktrees {
                            SheetTab::Worktrees
                        } else {
                            SheetTab::PullRequests
                        },
                        cx,
                    );
                } else {
                    self.voice_note = Some("White Dragon Horse · No active repo stream".into());
                }
            }
            CompanionKind::LilyPadWork => {
                if !working.is_empty() {
                    self.voice_note = None;
                    self.jump_next(&working, cx);
                } else {
                    self.voice_note =
                        Some("NW Lotus · Pond is calm — no agents coding right now".into());
                }
            }
            CompanionKind::LilyPadReady => {
                if !ready.is_empty() {
                    self.voice_note = None;
                    self.jump_next(&ready, cx);
                } else if !done.is_empty() {
                    self.voice_note = None;
                    self.jump_next(&done, cx);
                } else {
                    self.voice_note = Some("SE Lotus · No completed turns yet".into());
                }
            }
        }
        cx.notify();
    }

    fn submit_prompt(&mut self, text: String, from_sheet: bool, cx: &mut Context<Self>) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        // Calmly quiet any ongoing spoken briefing while user interacts
        self.voice.interrupt_speech();
        let target = self.selected.clone().or_else(|| {
            self.snapshot
                .terminals
                .values()
                .find(|t| t.is_live() && t.is_agent())
                .map(|t| t.address.clone())
        });
        let Some(addr) = target else { return };
        let force = self
            .snapshot
            .terminals
            .get(&addr)
            .is_some_and(|t| t.effective_state().needs_attention());

        if from_sheet {
            self.sheet_composer.update(cx, |inp, cx| inp.clear(cx));
        } else {
            self.pond_composer.update(cx, |inp, cx| inp.clear(cx));
        }
        self.stage
            .update(cx, |st, cx| st.drop_prompt(&addr, &trimmed, cx));
        self.store.send(StoreCommand::SendPrompt {
            terminal: addr.clone(),
            text: trimmed,
            force,
        });

        if let Some(t) = self.snapshot.terminals.get(&addr)
            && t.effective_state() == AgentState::DoneUnread
        {
            self.store.send(StoreCommand::MarkSeen {
                terminal: addr,
                turn: t.turn,
            });
        }
        cx.notify();
    }

    fn run_quick_action(&mut self, addr: &str, action: QuickAction, cx: &mut Context<Self>) {
        self.voice.interrupt_speech();
        match action {
            QuickAction::Keys { keys, .. } => {
                self.store.send(StoreCommand::SendKeys {
                    terminal: addr.to_string(),
                    keys,
                });
            }
            QuickAction::Send { text, .. } => {
                self.store.send(StoreCommand::SendPrompt {
                    terminal: addr.to_string(),
                    text,
                    force: true,
                });
            }
            QuickAction::Interrupt { .. } => {
                self.store.send(StoreCommand::Interrupt {
                    terminal: addr.to_string(),
                });
            }
            QuickAction::MarkSeen { .. } => {
                if let Some(t) = self.snapshot.terminals.get(addr) {
                    self.store.send(StoreCommand::MarkSeen {
                        terminal: addr.to_string(),
                        turn: t.turn,
                    });
                }
            }
        }
        cx.notify();
    }

    fn jump_next(&mut self, queue: &[String], cx: &mut Context<Self>) {
        if queue.is_empty() {
            return;
        }
        let next = if let Some(cur) = &self.selected {
            let pos = queue.iter().position(|a| a == cur);
            match pos {
                Some(idx) => queue[(idx + 1) % queue.len()].clone(),
                None => queue[0].clone(),
            }
        } else {
            queue[0].clone()
        };
        self.open_agent(next, cx);
    }

    fn spawn_in_active_project(&mut self, command: &str, cx: &mut Context<Self>) {
        let (cwd, machine) = self
            .selected
            .as_ref()
            .and_then(|a| self.snapshot.terminals.get(a))
            .map(|t| (Some(t.live_cwd().to_string()), t.machine().map(str::to_string)))
            .unwrap_or((None, None));
        let argv = if command.trim().is_empty() {
            Vec::new()
        } else {
            vec![command.to_string()]
        };
        self.store.send(StoreCommand::RunAgent {
            argv,
            cwd,
            machine,
            name: None,
        });
        self.show_spawn_menu = false;
        cx.notify();
    }

    fn handle_palette_action(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        self.show_palette = false;
        match action {
            PaletteAction::SelectTerminal(addr) => self.open_agent(addr, cx),
            PaletteAction::JumpNextNeedsYou => {
                let q = self.snapshot.needs_you.clone();
                self.jump_next(&q, cx);
            }
            PaletteAction::JumpNextReady => {
                let q = self.snapshot.ready_for_review.clone();
                self.jump_next(&q, cx);
            }
            PaletteAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
            }
            PaletteAction::CycleWaterTheme => {
                self.cycle_water_theme(cx);
            }
            PaletteAction::CycleWeather => {
                self.cycle_weather(cx);
            }
            PaletteAction::ToggleSceneStyle => {
                self.stage.update(cx, |st, cx| {
                    let next = st.scene_kind().next();
                    st.set_scene(next, cx);
                });
            }
            PaletteAction::CycleCastPreset => {
                self.stage.update(cx, |st, cx| {
                    let next = st.cast_preset().next();
                    st.set_cast_preset(next, cx);
                });
            }
            PaletteAction::CycleVoicePersona => {
                self.voice_note = Some(self.voice.cycle_voice_mode_and_preview());
            }
            PaletteAction::SelectVoicePersona(id) => {
                if let Some(note) = self.voice.select_persona_and_preview(&id) {
                    self.voice_note = Some(note);
                }
            }
            PaletteAction::ToggleVoiceCastMode => {
                self.voice_note = Some(self.voice.toggle_cast_mode_and_preview());
            }
            PaletteAction::ReloadVoices => {
                self.voice_note = Some(self.voice.reload_voices());
            }
            PaletteAction::ToggleVoiceListen => {
                self.voice.toggle_listening();
            }
            PaletteAction::ToggleAutoSpeak => {
                let on = self.voice.toggle_auto_speak();
                self.voice_note = Some(if on {
                    format!("Auto-speak on ({})", self.voice.tts_label())
                } else {
                    "Auto-speak muted".into()
                });
            }
            PaletteAction::ReadSelectedSummary => {
                self.speak_selected_summary();
            }
            PaletteAction::CyclePortraitInspector => {
                self.portrait_insp_mode = self.portrait_insp_mode.next();
            }
            PaletteAction::CyclePortraitNav => {
                self.portrait_nav_mode = self.portrait_nav_mode.next();
            }
            PaletteAction::TogglePondScope => {
                if self.project_filter.is_some() {
                    self.set_project_filter(None, cx);
                } else if let Some(addr) = &self.selected
                    && let Some(t) = self.snapshot.terminals.get(addr)
                {
                    self.set_project_filter(Some(t.project_name()), cx);
                }
            }
            PaletteAction::SpawnAgent { command } => {
                self.spawn_in_active_project(&command, cx);
            }
            PaletteAction::Close => {}
        }
        cx.notify();
    }

    fn cycle_water_theme(&mut self, cx: &mut Context<Self>) {
        Theme::cycle_water_theme();
        self.stage
            .update(cx, |st, cx| st.set_palette(Theme::scene_palette(), cx));
        self.terminal_view
            .update(cx, |tv, cx| tv.set_theme(Theme::term_theme(), cx));
        cx.notify();
    }

    fn cycle_weather(&mut self, cx: &mut Context<Self>) {
        self.stage.update(cx, |st, cx| {
            let next = st.weather().next();
            st.set_weather(next, cx);
        });
        cx.notify();
    }

    fn handle_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let cmd = Theme::is_cmd_modifier(&ks.modifiers);
        if cmd && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("k") {
            self.show_palette = !self.show_palette;
            self.show_project_menu = false;
            self.show_spawn_menu = false;
            if self.show_palette {
                let snap = self.snapshot.clone();
                let personas = self.voice.personas();
                let cast_mode = self.voice.cast_mode();
                let tts_label = self.voice.tts_label();
                self.palette.update(cx, |pal, cx| {
                    pal.open_with(snap, personas, cast_mode, tts_label, window, cx)
                });
            }
            cx.stop_propagation();
            cx.notify();
        } else if cmd && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("b") {
            self.sidebar_open = !self.sidebar_open;
            cx.stop_propagation();
            cx.notify();
        } else if cmd && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("m") {
            self.voice.toggle_listening();
            cx.stop_propagation();
            cx.notify();
        } else if ks.key == "escape" {
            if self.show_palette || self.show_project_menu || self.show_spawn_menu {
                self.show_palette = false;
                self.show_project_menu = false;
                self.show_spawn_menu = false;
                cx.stop_propagation();
                cx.notify();
            } else if self.inspector_open {
                self.inspector_open = false;
                self.inspector_full = false;
                self.sync_child_views(cx);
                cx.stop_propagation();
                cx.notify();
            }
        }
    }

    fn unique_projects(&self) -> Vec<(String, usize, bool, bool)> {
        let mut map: std::collections::BTreeMap<String, (usize, bool, bool)> =
            std::collections::BTreeMap::new();
        for t in self.snapshot.terminals.values().filter(|t| t.is_live()) {
            let name = t.project_name();
            let entry = map.entry(name).or_insert((0, false, false));
            if t.is_agent() {
                entry.0 += 1;
            }
            let st = t.effective_state();
            if st.needs_attention() {
                entry.1 = true;
            }
            if st == AgentState::DoneUnread {
                entry.2 = true;
            }
        }
        let mut out: Vec<_> = map
            .into_iter()
            .filter(|(_, (agents, needs, ready))| *agents > 0 || *needs || *ready)
            .map(|(name, (count, needs, ready))| (name, count, needs, ready))
            .collect();
        out.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// Landscape collapsible left sidebar (dark Inkstone only).
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects = self.unique_projects();
        let live_total = self
            .snapshot
            .terminals
            .values()
            .filter(|t| t.is_live())
            .count();

        let mut proj_rows: Vec<gpui::AnyElement> = Vec::new();
        let all_active = self.project_filter.is_none();
        proj_rows.push(
            div()
                .id("sb-proj-all")
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(if all_active { Theme::surface() } else { Theme::chrome() })
                .hover(|s| s.bg(Theme::hover()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.set_project_filter(None, cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(if all_active {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if all_active { Theme::text() } else { Theme::muted() })
                        .child("All ponds"),
                )
                .into_any_element(),
        );

        for (i, (pname, _cnt, has_needs, has_ready)) in projects.iter().enumerate() {
            let active = self.project_filter.as_deref() == Some(pname.as_str());
            let p_clone = pname.clone();
            proj_rows.push(
                div()
                    .id(SharedString::from(format!("sb-proj-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if active { Theme::surface() } else { Theme::chrome() })
                    .hover(|s| s.bg(Theme::hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.set_project_filter(Some(p_clone.clone()), cx);
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if active {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if active { Theme::text() } else { Theme::muted() })
                            .child(pname.clone()),
                    )
                    .when(*has_needs || *has_ready, |el| {
                        el.child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .flex_shrink_0()
                                .bg(if *has_needs {
                                    Theme::blocked()
                                } else {
                                    Theme::ready()
                                }),
                        )
                    })
                    .into_any_element(),
            );
        }

        let agents = self.visible_live_agents();
        let shell_count = self
            .snapshot
            .terminals
            .values()
            .filter(|t| {
                t.is_live()
                    && !t.is_agent()
                    && self
                        .project_filter
                        .as_deref()
                        .is_none_or(|p| p == t.project_name())
            })
            .count();

        let agent_rows: Vec<_> = agents
            .into_iter()
            .map(|t| {
                let addr = t.address.clone();
                let st = t.effective_state();
                let sel = self.selected.as_deref() == Some(addr.as_str());
                let resting = matches!(
                    st,
                    AgentState::Idle | AgentState::DoneRead | AgentState::Shell | AgentState::Finished
                );
                let col = Theme::state_fg(st);
                let whisper = match st {
                    AgentState::Blocked | AgentState::Error => Some("needs"),
                    AgentState::DoneUnread => Some("ready"),
                    AgentState::Working => Some("active"),
                    _ => None,
                };
                div()
                    .id(SharedString::from(format!("sb-ag-{addr}")))
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(10.0))
                    .py(px(7.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if sel { Theme::surface() } else { Theme::chrome() })
                    .hover(|s| s.bg(Theme::hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.open_agent(addr.clone(), cx);
                        }),
                    )
                    .child(
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .bg(if resting { Theme::chrome() } else { col })
                            .when(resting, |el| el.border_1().border_color(Theme::dim())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_xs()
                            .font_weight(if sel {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(if sel || !resting {
                                Theme::text()
                            } else {
                                Theme::muted()
                            })
                            .child(t.display_name()),
                    )
                    .when_some(whisper, |el, word| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(col)
                                .flex_shrink_0()
                                .child(word),
                        )
                    })
            })
            .collect();

        let cast_label = self.stage.read(cx).cast_preset().label();

        div()
            .flex()
            .flex_col()
            .w(px(244.0))
            .h_full()
            .flex_shrink_0()
            .bg(Theme::chrome())
            .border_r_1()
            .border_color(Theme::border_soft())
            .p(px(12.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb(px(12.0))
                    .child(
                        div()
                            .id("sb-collapse")
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded(px(8.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .text_color(Theme::muted())
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.sidebar_open = false;
                                    cx.notify();
                                }),
                            )
                            .child("☰"),
                    )
                    .child(
                        div()
                            .id("sb-new-agent")
                            .px(px(10.0))
                            .h(px(32.0))
                            .rounded(px(8.0))
                            .bg(Theme::surface())
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(Theme::text())
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.show_spawn_menu = !this.show_spawn_menu;
                                    this.show_project_menu = false;
                                    cx.notify();
                                }),
                            )
                            .child("+ New Agent"),
                    ),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(Theme::dim())
                    .child("PROJECTS"),
            )
            .child(
                div()
                    .id("sb-proj-scroll")
                    .max_h(px(170.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .mb(px(14.0))
                    .children(proj_rows),
            )
            .child(
                div()
                    .px(px(8.0))
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(Theme::dim())
                    .child("AGENTS IN POND"),
            )
            .child(
                div()
                    .id("sb-agent-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .children(agent_rows),
            )
            .when(shell_count > 0, |el| {
                el.child(
                    div()
                        .id("sb-toggle-shells")
                        .px(px(8.0))
                        .py(px(6.0))
                        .text_xs()
                        .text_color(Theme::dim())
                        .cursor_pointer()
                        .hover(|s| s.text_color(Theme::muted()))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.show_shells = !this.show_shells;
                                cx.notify();
                            }),
                        )
                        .child(if self.show_shells {
                            format!("Hide {shell_count} shells")
                        } else {
                            format!("Show {shell_count} shells")
                        }),
                )
            })
            .child(
                div()
                    .pt(px(10.0))
                    .mt(px(4.0))
                    .border_t_1()
                    .border_color(Theme::border_soft())
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .text_xs()
                    .text_color(Theme::dim())
                    .child(format!("herdr-core · {live_total} live"))
                    .child(
                        div()
                            .id("sb-cast-cycle")
                            .cursor_pointer()
                            .hover(|s| s.text_color(Theme::text()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.stage.update(cx, |st, cx| {
                                        let next = st.cast_preset().next();
                                        st.set_cast_preset(next, cx);
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(cast_label),
                    ),
            )
    }

    /// Slim Portrait Navigation (replaces wide left sidebar on portrait screens!).
    fn render_portrait_nav(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let agents = self.visible_live_agents();
        match self.portrait_nav_mode {
            PortraitNavMode::SlimRibbon => {
                let chips: Vec<_> = agents
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        let addr = t.address.clone();
                        let st = t.effective_state();
                        let col = Theme::state_fg(st);
                        let sel = self.selected.as_deref() == Some(addr.as_str());
                        div()
                            .id(SharedString::from(format!("pnav-chip-{i}")))
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .bg(if sel { Theme::selected() } else { Theme::glass() })
                            .border_1()
                            .border_color(if sel { col } else { Theme::border_soft() })
                            .text_xs()
                            .text_color(if sel { Theme::text() } else { Theme::muted() })
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.open_agent(addr.clone(), cx);
                                }),
                            )
                            .child(div().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(col))
                            .child(t.display_name())
                    })
                    .collect();

                div()
                    .id("portrait-ribbon")
                    .absolute()
                    .top(px(52.0))
                    .left(px(12.0))
                    .right(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .overflow_hidden()
                    .children(chips)
                    .child(
                        div()
                            .id("pnav-spawn-btn")
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(14.0))
                            .bg(Theme::glass())
                            .border_1()
                            .border_color(Theme::border_soft())
                            .flex()
                            .items_center()
                            .flex_shrink_0()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(Theme::working())
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_spawn_menu = !this.show_spawn_menu;
                                    cx.notify();
                                }),
                            )
                            .child("+ New"),
                    )
                    .into_any_element()
            }
            PortraitNavMode::TopTray => {
                let rows: Vec<_> = agents
                    .into_iter()
                    .take(8)
                    .enumerate()
                    .map(|(i, t)| {
                        let addr = t.address.clone();
                        let st = t.effective_state();
                        let col = Theme::state_fg(st);
                        let sel = self.selected.as_deref() == Some(addr.as_str());
                        div()
                            .id(SharedString::from(format!("ptray-ag-{i}")))
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(8.0))
                            .bg(if sel { Theme::surface() } else { Theme::chrome() })
                            .border_1()
                            .border_color(if sel { Theme::border_strong() } else { Theme::border_soft() })
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.sidebar_open = false;
                                    this.open_agent(addr.clone(), cx);
                                }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w(px(0.0))
                                    .flex_1()
                                    .child(div().w(px(6.0)).h(px(6.0)).rounded(px(3.0)).bg(col))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Theme::text())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(t.display_name()),
                                    ),
                            )
                            .child(div().text_size(px(11.0)).text_color(col).child(st.label()))
                    })
                    .collect();

                div()
                    .id("portrait-top-tray")
                    .absolute()
                    .top(px(54.0))
                    .left(px(12.0))
                    .right(px(12.0))
                    .p(px(12.0))
                    .rounded(px(16.0))
                    .bg(Theme::glass())
                    .border_1()
                    .border_color(Theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(Theme::muted())
                                    .child("AGENTS IN POND"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .id("ptray-new")
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(7.0))
                                            .bg(Theme::surface())
                                            .text_xs()
                                            .text_color(Theme::working())
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.show_spawn_menu = !this.show_spawn_menu;
                                                    cx.notify();
                                                }),
                                            )
                                            .child("+ New"),
                                    )
                                    .child(
                                        div()
                                            .id("ptray-close")
                                            .w(px(24.0))
                                            .h(px(24.0))
                                            .rounded(px(6.0))
                                            .bg(Theme::surface())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(Theme::muted())
                                            .cursor_pointer()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.sidebar_open = false;
                                                    cx.notify();
                                                }),
                                            )
                                            .child("✕"),
                                    ),
                            ),
                    )
                    .child(div().flex().flex_col().gap(px(4.0)).children(rows))
                    .into_any_element()
            }
        }
    }

    /// Minimal floating top header resting lightly over the pond.
    fn render_floating_header(&self, is_portrait: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let project_label = self
            .project_filter
            .clone()
            .unwrap_or_else(|| "All ponds".into());
        let needs_n = self.snapshot.needs_you.len();
        let ready_n = self.snapshot.ready_for_review.len();
        let show_back = self.inspector_open && self.inspector_full;
        let hide_right_cluster = self.inspector_open && !is_portrait;
        let weather = self.stage.read(cx).weather();

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(52.0))
            .px(px(14.0))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .when(!self.sidebar_open || is_portrait, |el| {
                        el.child(
                            div()
                                .id("hdr-open-sidebar")
                                .w(px(32.0))
                                .h(px(32.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
                                .border_1()
                                .border_color(Theme::border_soft())
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_sm()
                                .text_color(Theme::text())
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::hover()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.sidebar_open = !this.sidebar_open;
                                        cx.notify();
                                    }),
                                )
                                .child("☰"),
                        )
                    })
                    .child(
                        div()
                            .id("hdr-project-pill")
                            .h(px(32.0))
                            .px(px(10.0))
                            .rounded(px(9.0))
                            .bg(Theme::glass())
                            .border_1()
                            .border_color(Theme::border_soft())
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .text_size(px(13.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(Theme::text())
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.show_project_menu = !this.show_project_menu;
                                    this.show_spawn_menu = false;
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded(px(4.0))
                                    .bg(Theme::seal_bg())
                                    .border_1()
                                    .border_color(Theme::blocked())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(10.5))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(Theme::blocked())
                                    .child("池"),
                            )
                            .child(project_label)
                            .child(div().text_xs().text_color(Theme::dim()).child("▾")),
                    )
                    .when(show_back, |el| {
                        el.child(
                            div()
                                .id("hdr-back-pond")
                                .h(px(32.0))
                                .px(px(11.0))
                                .rounded(px(9.0))
                                .bg(Theme::surface())
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(Theme::text())
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::hover()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.inspector_open = false;
                                        this.inspector_full = false;
                                        this.sync_child_views(cx);
                                        cx.notify();
                                    }),
                                )
                                .child("← Pond"),
                        )
                    }),
            )
            .when(!hide_right_cluster, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .when(needs_n > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-needs-pill")
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::blocked_bg())
                                    .border_1()
                                    .border_color(Theme::border_soft())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(Theme::blocked())
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            let q = this.snapshot.needs_you.clone();
                                            this.jump_next(&q, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::blocked()),
                                    )
                                    .child(if is_portrait {
                                        format!("{needs_n} needs")
                                    } else {
                                        format!(
                                            "{needs_n} {}",
                                            if needs_n == 1 { "needs you" } else { "need you" }
                                        )
                                    }),
                            )
                        })
                        .when(ready_n > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-ready-pill")
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::ready_bg())
                                    .border_1()
                                    .border_color(Theme::border_soft())
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(Theme::ready())
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            let q = this.snapshot.ready_for_review.clone();
                                            this.jump_next(&q, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(7.0))
                                            .h(px(7.0))
                                            .rounded(px(4.0))
                                            .bg(Theme::ready()),
                                    )
                                    .child(format!("{ready_n} ready")),
                            )
                        })
                        .child(
                            div()
                                .id("hdr-weather-btn")
                                .h(px(32.0))
                                .px(px(9.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
                                .border_1()
                                .border_color(Theme::border_soft())
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(Theme::accent())
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.cycle_weather(cx);
                                    }),
                                )
                                .child(weather.seal())
                                .when(!is_portrait, |el| {
                                    el.child(
                                        div()
                                            .text_color(Theme::muted())
                                            .child(weather.short_label()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("hdr-water-theme-btn")
                                .h(px(32.0))
                                .px(px(9.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
                                .border_1()
                                .border_color(Theme::border_soft())
                                .flex()
                                .items_center()
                                .gap(px(5.0))
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(Theme::accent())
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.cycle_water_theme(cx);
                                    }),
                                )
                                .child(Theme::water_theme().seal())
                                .when(!is_portrait, |el| {
                                    el.child(
                                        div()
                                            .text_color(Theme::muted())
                                            .child(Theme::water_theme().short_label()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id("hdr-cmd-btn")
                                .h(px(32.0))
                                .px(px(10.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
                                .border_1()
                                .border_color(Theme::border_soft())
                                .flex()
                                .items_center()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(Theme::muted())
                                .cursor_pointer()
                                .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.show_palette = true;
                                        let snap = this.snapshot.clone();
                                        let personas = this.voice.personas();
                                        let cast_mode = this.voice.cast_mode();
                                        let tts_label = this.voice.tts_label();
                                        this.palette.update(cx, |pal, cx| {
                                            pal.open_with(
                                                snap, personas, cast_mode, tts_label, window, cx,
                                            )
                                        });
                                        cx.notify();
                                    }),
                                )
                                .child(Theme::shortcut_label("K")),
                        ),
                )
            })
    }

    /// Lacquered Inkstone Scroll Colophon Dock (wrapped multi-line rolling summary, red seal stamp,
    /// repo diff/turn strip, queue stepper, multi-actions, and voice-enabled composer pill).
    fn render_floating_bottom(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let visible = self.visible_live_agents();
        let total_agents = visible.len();
        let focus_addr = self
            .selected
            .clone()
            .filter(|a| self.snapshot.terminals.contains_key(a))
            .or_else(|| self.snapshot.needs_you.first().cloned())
            .or_else(|| self.snapshot.ready_for_review.first().cloned())
            .or_else(|| visible.first().map(|t| t.address.clone()));

        let cur_idx = focus_addr
            .as_deref()
            .and_then(|a| visible.iter().position(|t| t.address == a))
            .unwrap_or(0);

        let colophon_card = focus_addr
            .as_ref()
            .and_then(|addr| self.snapshot.terminals.get(addr))
            .map(|term| {
                let addr = term.address.clone();
                let st = term.effective_state();
                let accent = Theme::state_fg(st);
                let seal = Theme::state_seal(st);

                let norm = term
                    .live_cwd()
                    .trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string();
                let repo = self.snapshot.repos.get(&norm);
                let branch = repo
                    .map(|r| r.branch.clone())
                    .unwrap_or_else(|| term.project_name());
                let (add_n, del_n) = repo.map(|r| (r.total_add, r.total_del)).unwrap_or((0, 0));

                let ctx_opt = self.snapshot.contexts.get(&addr);
                let summary_text = ctx_opt
                    .map(|c| {
                        if !c.summary.is_empty() {
                            c.summary.clone()
                        } else {
                            c.headline.clone()
                        }
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        format!(
                            "{} · {} in {}",
                            st.label(),
                            term.app_name(),
                            term.project_name()
                        )
                    });
                let provider_tag = ctx_opt.and_then(|c| c.summary_provider.clone());

                let mut action_btns: Vec<gpui::AnyElement> = Vec::new();
                if let Some(ctx) = ctx_opt {
                    for (i, qa) in ctx.quick_actions.iter().take(3).enumerate() {
                        let (label, bg, fg, bordered) = match qa {
                            QuickAction::Keys { label, emphasis, .. }
                            | QuickAction::Send { label, emphasis, .. } => match emphasis {
                                ActionEmphasis::Primary => {
                                    (label.clone(), Theme::working(), Theme::bg(), false)
                                }
                                ActionEmphasis::Danger => {
                                    (label.clone(), Theme::chrome(), Theme::blocked(), true)
                                }
                                ActionEmphasis::Secondary => {
                                    (label.clone(), Theme::surface(), Theme::text(), false)
                                }
                            },
                            QuickAction::MarkSeen { label } => {
                                (label.clone(), Theme::ready(), Theme::bg(), false)
                            }
                            QuickAction::Interrupt { label } => {
                                (label.clone(), Theme::chrome(), Theme::blocked(), true)
                            }
                        };
                        let act = qa.clone();
                        let a_c = addr.clone();
                        action_btns.push(
                            div()
                                .id(SharedString::from(format!("col-qa-{i}")))
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .bg(bg)
                                .when(bordered, |el| el.border_1().border_color(Theme::border()))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .cursor_pointer()
                                .hover(|s| s.opacity(0.9))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.run_quick_action(&a_c, act.clone(), cx);
                                    }),
                                )
                                .child(label)
                                .into_any_element(),
                        );
                    }
                }
                let addr_open = addr.clone();

                let accent_clear = Rgba {
                    r: accent.r,
                    g: accent.g,
                    b: accent.b,
                    a: 0.0,
                };
                let accent_peak = Rgba {
                    r: accent.r,
                    g: accent.g,
                    b: accent.b,
                    a: 0.92,
                };

                div()
                    .w_full()
                    .max_w(px(660.0))
                    .rounded(px(16.0))
                    .bg(Theme::glass())
                    .border_1()
                    .border_color(Theme::border())
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // Wu Xing top accent hairline: silky fade transparent -> accent -> transparent
                    .child(
                        div()
                            .w_full()
                            .h(px(2.0))
                            .px(px(12.0))
                            .flex()
                            .child(div().flex_1().h_full().bg(linear_gradient(
                                90.0,
                                linear_color_stop(accent_clear, 0.0),
                                linear_color_stop(accent_peak, 1.0),
                            )))
                            .child(div().flex_1().h_full().bg(linear_gradient(
                                90.0,
                                linear_color_stop(accent_peak, 0.0),
                                linear_color_stop(accent_clear, 1.0),
                            ))),
                    )
                    .child(
                        div()
                            .px(px(15.0))
                            .py(px(11.0))
                            .flex()
                            .flex_col()
                            .gap(px(7.0))
                            // Top metadata strip: Red Seal + Name + App + Git Diff + Queue Stepper
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .child(
                                                div()
                                                    .w(px(20.0))
                                                    .h(px(20.0))
                                                    .rounded(px(4.0))
                                                    .flex_shrink_0()
                                                    .bg(Theme::seal_bg())
                                                    .border_1()
                                                    .border_color(accent)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(px(11.0))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(accent)
                                                    .child(seal),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(Theme::text())
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(term.display_name()),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.0))
                                                    .py(px(1.5))
                                                    .rounded(px(5.0))
                                                    .bg(Theme::surface())
                                                    .font_family(Theme::mono_font())
                                                    .text_size(px(10.5))
                                                    .text_color(Theme::muted())
                                                    .flex_shrink_0()
                                                    .child(term.app_name()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(7.0))
                                            .flex_shrink_0()
                                            .when(add_n > 0 || del_n > 0, |el| {
                                                el.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap(px(4.0))
                                                        .font_family(Theme::mono_font())
                                                        .text_size(px(11.0))
                                                        .child(
                                                            div()
                                                                .text_color(Theme::add_fg())
                                                                .child(format!("+{add_n}")),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(Theme::del_fg())
                                                                .child(format!("-{del_n}")),
                                                        ),
                                                )
                                            })
                                            .when(total_agents > 1, |el| {
                                                el.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .rounded(px(6.0))
                                                        .bg(Theme::surface())
                                                        .border_1()
                                                        .border_color(Theme::border_soft())
                                                        .font_family(Theme::mono_font())
                                                        .text_size(px(11.0))
                                                        .child(
                                                            div()
                                                                .id("col-prev-agent")
                                                                .px(px(6.0))
                                                                .py(px(2.0))
                                                                .text_color(Theme::muted())
                                                                .cursor_pointer()
                                                                .hover(|s| s.text_color(Theme::text()))
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    cx.listener(|this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.step_selected(-1, cx);
                                                                    }),
                                                                )
                                                                .child("‹"),
                                                        )
                                                        .child(
                                                            div()
                                                                .px(px(3.0))
                                                                .text_color(Theme::text())
                                                                .child(format!(
                                                                    "{}/{}",
                                                                    cur_idx + 1,
                                                                    total_agents
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("col-next-agent")
                                                                .px(px(6.0))
                                                                .py(px(2.0))
                                                                .text_color(Theme::muted())
                                                                .cursor_pointer()
                                                                .hover(|s| s.text_color(Theme::text()))
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    cx.listener(|this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.step_selected(1, cx);
                                                                    }),
                                                                )
                                                                .child("›"),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            // Wrapped multi-line rolling summary (never clipped to 1 line!)
                            .child(
                                div()
                                    .text_xs()
                                    .line_height(px(17.5))
                                    .text_color(Theme::text())
                                    .child(summary_text),
                            )
                            // Bottom action & status strip
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .pt(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .min_w(px(0.0))
                                            .flex_1()
                                            .font_family(Theme::mono_font())
                                            .text_size(px(10.5))
                                            .text_color(Theme::dim())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(format!("{branch} · t{}", term.turn))
                                            .when_some(provider_tag, |el, prov| {
                                                el.child(
                                                    div()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(Theme::accent_bg())
                                                        .text_color(Theme::accent())
                                                        .child(prov),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .flex_shrink_0()
                                            .children(action_btns)
                                            .child(
                                                div()
                                                    .id("col-open-btn")
                                                    .px(px(10.0))
                                                    .py(px(5.0))
                                                    .rounded(px(8.0))
                                                    .border_1()
                                                    .border_color(Theme::border())
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .text_color(Theme::text())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Theme::hover()))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_agent(addr_open.clone(), cx);
                                                        }),
                                                    )
                                                    .child("Open"),
                                            )
                                            .child(
                                                div()
                                                    .id("col-speak-btn")
                                                    .px(px(8.0))
                                                    .py(px(5.0))
                                                    .rounded(px(8.0))
                                                    .border_1()
                                                    .border_color(Theme::border())
                                                    .text_xs()
                                                    .text_color(Theme::accent())
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(Theme::hover()))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            cx.stop_propagation();
                                                            this.speak_selected_summary();
                                                            cx.notify();
                                                        }),
                                                    )
                                                    .child("🔊"),
                                            ),
                                    ),
                            ),
                    )
            });

        let selected_term = self
            .selected
            .as_ref()
            .and_then(|a| self.snapshot.terminals.get(a));
        let target_name = selected_term
            .map(|t| t.display_name())
            .unwrap_or_else(|| "Select koi".into());
        let target_dot = selected_term
            .map(|t| Theme::state_fg(t.effective_state()))
            .unwrap_or_else(Theme::dim);
        let target_addr_opt = self.selected.clone();
        let is_listening = self.voice.is_listening();
        let auto_speak = self.voice.auto_speak();
        let (voice_seal, voice_name) = self.voice.active_voice_badge();
        let voice_cast_on = self.voice.cast_mode();
        let short_voice: String = voice_name
            .split_whitespace()
            .last()
            .unwrap_or(&voice_name)
            .chars()
            .take(9)
            .collect();
        let voice_note = self.voice_note.clone();

        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(18.0))
            .px(px(16.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(9.0))
            .when_some(voice_note, |el, note| {
                el.child(
                    div()
                        .id("pond-status-whisper")
                        .px(px(12.0))
                        .py(px(4.0))
                        .rounded(px(12.0))
                        .bg(Theme::accent_bg())
                        .border_1()
                        .border_color(Theme::border_soft())
                        .text_size(px(11.0))
                        .text_color(Theme::accent())
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.85))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.voice_note = None;
                                cx.notify();
                            }),
                        )
                        .child(note),
                )
            })
            .when_some(colophon_card, |el, card| el.child(card))
            // Fluid Composer Pill with Mic Push-to-Talk & Calm Auto-Speak Controls
            .child(
                div()
                    .w_full()
                    .max_w(px(660.0))
                    .h(px(46.0))
                    .rounded(px(23.0))
                    .bg(Theme::glass())
                    .border_1()
                    .border_color(if is_listening {
                        Theme::accent()
                    } else {
                        Theme::border()
                    })
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("pill-target-chip")
                            .h(px(29.0))
                            .px(px(10.0))
                            .rounded(px(14.5))
                            .bg(Theme::surface())
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .max_w(px(145.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(a) = target_addr_opt.clone() {
                                        this.open_agent(a, cx);
                                    }
                                }),
                            )
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .bg(target_dot),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(Theme::text())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(target_name),
                            ),
                    )
                    .child(div().flex_1().min_w(px(0.0)).child(self.pond_composer.clone()))
                    // Live Voice Persona / Xiyouji Cast Mode Switcher (click to cycle + preview!)
                    .child(
                        div()
                            .id("pill-voice-persona-btn")
                            .h(px(30.0))
                            .px(px(8.0))
                            .rounded(px(15.0))
                            .flex_shrink_0()
                            .bg(if voice_cast_on {
                                Theme::ready_bg()
                            } else {
                                Theme::surface()
                            })
                            .border_1()
                            .border_color(if voice_cast_on {
                                Theme::ready()
                            } else {
                                Theme::border_soft()
                            })
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if voice_cast_on {
                                Theme::ready()
                            } else {
                                Theme::accent()
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.voice_note =
                                        Some(this.voice.cycle_voice_mode_and_preview());
                                    cx.notify();
                                }),
                            )
                            .child(voice_seal)
                            .child(
                                div()
                                    .text_color(if voice_cast_on {
                                        Theme::ready()
                                    } else {
                                        Theme::muted()
                                    })
                                    .child(short_voice),
                            ),
                    )
                    // Calm Auto-Speak Toggle
                    .child(
                        div()
                            .id("pill-autospeak-btn")
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(15.0))
                            .flex_shrink_0()
                            .bg(if auto_speak {
                                Theme::accent_bg()
                            } else {
                                Theme::surface()
                            })
                            .border_1()
                            .border_color(if auto_speak {
                                Theme::accent()
                            } else {
                                Theme::border_soft()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(if auto_speak {
                                Theme::accent()
                            } else {
                                Theme::dim()
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    let on = this.voice.toggle_auto_speak();
                                    this.voice_note = Some(if on {
                                        format!("Auto-speak on ({})", this.voice.tts_label())
                                    } else {
                                        "Auto-speak muted".into()
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(if auto_speak { "🔊" } else { "🔇" }),
                    )
                    // Voice Input Mic Toggle (cpal -> STT + live pond ripples!)
                    .child(
                        div()
                            .id("pill-mic-btn")
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(15.0))
                            .flex_shrink_0()
                            .bg(if is_listening {
                                Theme::blocked_bg()
                            } else {
                                Theme::surface()
                            })
                            .border_1()
                            .border_color(if is_listening {
                                Theme::blocked()
                            } else {
                                Theme::border_soft()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .text_color(if is_listening {
                                Theme::blocked()
                            } else {
                                Theme::accent()
                            })
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.voice.toggle_listening();
                                    cx.notify();
                                }),
                            )
                            .child(if is_listening { "●" } else { "🎙" }),
                    )
                    // Send & Toss Pellet
                    .child(
                        div()
                            .id("pill-send-btn")
                            .w(px(30.0))
                            .h(px(30.0))
                            .rounded(px(15.0))
                            .flex_shrink_0()
                            .bg(Theme::send_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(Theme::send_fg())
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    let text = this.pond_composer.read(cx).value().to_string();
                                    this.submit_prompt(text, false, cx);
                                }),
                            )
                            .child("↑"),
                    ),
            )
    }

    /// Adaptive Agent Inspector Sheet:
    /// - Landscape: 540px right slide-over drawer (or Full Focus)
    /// - Portrait: Compact ~30% Bottom Peek Drawer / Floating Water Card / Top 30% Sheet (or Full Focus)
    fn render_inspector_sheet(
        &self,
        is_portrait: bool,
        vp_h: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected_term = self
            .selected
            .as_ref()
            .and_then(|a| self.snapshot.terminals.get(a));

        let (title, meta, state, addr_opt) = match selected_term {
            Some(t) => {
                let norm = t
                    .live_cwd()
                    .trim()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_string();
                let branch = self
                    .snapshot
                    .repos
                    .get(&norm)
                    .map(|r| r.branch.clone())
                    .unwrap_or_else(|| "workspace".into());
                (
                    t.display_name(),
                    format!("{} · {branch} · {}", t.project_name(), t.app_name()),
                    t.effective_state(),
                    Some(t.address.clone()),
                )
            }
            None => (
                "No Agent Selected".into(),
                String::new(),
                AgentState::Idle,
                None,
            ),
        };

        let (file_cnt, pr_cnt, _wt_cnt) = self.diff_panel.read(cx).counts();
        let compact = is_portrait && !self.inspector_full;
        let seal = Theme::state_seal(state);
        let state_col = Theme::state_fg(state);

        let tab_pill = |id: &'static str, label: String, tab: SheetTab| {
            let active = self.sheet_tab == tab;
            div()
                .id(id)
                .px(px(if compact { 7.0 } else { 10.0 }))
                .py(px(if compact { 3.5 } else { 5.0 }))
                .rounded(px(7.0))
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .cursor_pointer()
                .bg(if active { Theme::chrome() } else { Theme::surface() })
                .text_color(if active { Theme::text() } else { Theme::muted() })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_sheet_tab(tab, cx);
                    }),
                )
                .child(label)
        };

        let banner = addr_opt.as_ref().and_then(|addr| {
            let ctx = self.snapshot.contexts.get(addr)?;
            if !state.needs_attention() && state != AgentState::DoneUnread {
                return None;
            }
            let is_blocked = state.needs_attention();
            let summary_line = if !ctx.summary.is_empty() {
                ctx.summary.clone()
            } else {
                ctx.headline.clone()
            };

            let btns: Vec<_> = ctx
                .quick_actions
                .iter()
                .take(if compact { 2 } else { 3 })
                .enumerate()
                .map(|(i, qa)| {
                    let (label, bg, fg, bordered) = match qa {
                        QuickAction::Keys { label, emphasis, .. }
                        | QuickAction::Send { label, emphasis, .. } => match emphasis {
                            ActionEmphasis::Primary => (label.clone(), Theme::working(), Theme::bg(), false),
                            ActionEmphasis::Danger => (label.clone(), Theme::chrome(), Theme::blocked(), true),
                            ActionEmphasis::Secondary => (label.clone(), Theme::surface(), Theme::text(), false),
                        },
                        QuickAction::MarkSeen { label } => (label.clone(), Theme::ready(), Theme::bg(), false),
                        QuickAction::Interrupt { label } => (label.clone(), Theme::chrome(), Theme::blocked(), true),
                    };
                    let act = qa.clone();
                    let a_c = addr.clone();
                    div()
                        .id(SharedString::from(format!("insp-qa-{i}")))
                        .px(px(9.0))
                        .py(px(4.5))
                        .rounded(px(7.0))
                        .bg(bg)
                        .when(bordered, |el| el.border_1().border_color(Theme::border()))
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.run_quick_action(&a_c, act.clone(), cx);
                            }),
                        )
                        .child(label)
                })
                .collect();

            Some(
                div()
                    .mx(px(if compact { 12.0 } else { 18.0 }))
                    .mt(px(if compact { 8.0 } else { 12.0 }))
                    .px(px(12.0))
                    .py(px(if compact { 7.0 } else { 10.0 }))
                    .rounded(px(10.0))
                    .bg(if is_blocked { Theme::blocked_bg() } else { Theme::ready_bg() })
                    .border_1()
                    .border_color(Theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(state_col)
                                    .child(if is_blocked {
                                        "Waiting for approval"
                                    } else {
                                        "Ready for review"
                                    }),
                            )
                            .child(div().flex().items_center().gap(px(6.0)).children(btns)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(Theme::text())
                            .child(summary_line),
                    ),
            )
        });

        let body = match self.sheet_tab {
            SheetTab::Terminal => div()
                .flex_1()
                .min_h(px(0.0))
                .mx(px(if compact { 12.0 } else { 18.0 }))
                .my(px(if compact { 8.0 } else { 12.0 }))
                .rounded(px(10.0))
                .overflow_hidden()
                .border_1()
                .border_color(Theme::border_soft())
                .child(self.terminal_view.clone())
                .into_any_element(),
            SheetTab::Changes | SheetTab::PullRequests | SheetTab::Worktrees => div()
                .flex_1()
                .min_h(px(0.0))
                .child(self.diff_panel.clone())
                .into_any_element(),
        };

        let mut sheet = div()
            .id("agent-inspector-sheet")
            .absolute()
            .flex()
            .flex_col()
            .bg(if compact { Theme::glass() } else { Theme::chrome() })
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        let peek_h = (vp_h * 0.32).clamp(248.0, 360.0);
        if self.inspector_full {
            sheet = sheet.inset_0();
        } else if is_portrait {
            match self.portrait_insp_mode {
                PortraitInspectorMode::PeekBottom => {
                    sheet = sheet
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(peek_h))
                        .rounded_t(px(18.0))
                        .border_t_1()
                        .border_color(Theme::border_strong());
                }
                PortraitInspectorMode::FloatingCard => {
                    sheet = sheet
                        .left(px(14.0))
                        .right(px(14.0))
                        .bottom(px(16.0))
                        .h(px((peek_h + 26.0).min(vp_h * 0.40)))
                        .rounded(px(18.0))
                        .border_1()
                        .border_color(Theme::border_strong());
                }
                PortraitInspectorMode::TopSheet => {
                    let top_off = if self.sidebar_open && self.portrait_nav_mode == PortraitNavMode::SlimRibbon {
                        88.0
                    } else {
                        56.0
                    };
                    sheet = sheet
                        .left(px(12.0))
                        .right(px(12.0))
                        .top(px(top_off))
                        .h(px((vp_h * 0.30).clamp(220.0, 320.0)))
                        .rounded(px(16.0))
                        .border_1()
                        .border_color(Theme::border_strong());
                }
            }
        } else {
            sheet = sheet
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(540.0))
                .border_l_1()
                .border_color(Theme::border());
        }

        let show_sheet_reply = !(compact && self.portrait_insp_mode == PortraitInspectorMode::TopSheet);

        sheet
            // Subtle peek handle bar on Portrait Bottom Peek sheet
            .when(compact && self.portrait_insp_mode == PortraitInspectorMode::PeekBottom, |el| {
                el.child(
                    div()
                        .w_full()
                        .pt(px(6.0))
                        .pb(px(2.0))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w(px(38.0))
                                .h(px(4.0))
                                .rounded(px(2.0))
                                .bg(Theme::border_strong()),
                        ),
                )
            })
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(if compact { 44.0 } else { 54.0 }))
                    .px(px(if compact { 12.0 } else { 18.0 }))
                    .border_b_1()
                    .border_color(Theme::border_soft())
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .when(self.inspector_full, |el| {
                                el.child(
                                    div()
                                        .id("sheet-back-btn")
                                        .px(px(9.0))
                                        .py(px(4.5))
                                        .rounded(px(8.0))
                                        .bg(Theme::surface())
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(Theme::text())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::hover()))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.inspector_open = false;
                                                this.inspector_full = false;
                                                this.sync_child_views(cx);
                                                cx.notify();
                                            }),
                                        )
                                        .child("← Pond"),
                                )
                            })
                            .child(
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .bg(Theme::seal_bg())
                                    .border_1()
                                    .border_color(state_col)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(state_col)
                                    .child(seal),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(Theme::text())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
                                    .when(!compact, |el| {
                                        el.child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(Theme::dim())
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(meta),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .p(px(2.0))
                                    .rounded(px(8.0))
                                    .bg(Theme::surface())
                                    .child(tab_pill(
                                        "tab-term",
                                        if compact { "Term".into() } else { "Terminal".into() },
                                        SheetTab::Terminal,
                                    ))
                                    .child(tab_pill(
                                        "tab-chg",
                                        if file_cnt > 0 {
                                            format!("Diff ({file_cnt})")
                                        } else {
                                            "Diff".into()
                                        },
                                        SheetTab::Changes,
                                    ))
                                    .child(tab_pill(
                                        "tab-pr",
                                        if pr_cnt > 0 {
                                            format!("PR ({pr_cnt})")
                                        } else {
                                            "PR".into()
                                        },
                                        SheetTab::PullRequests,
                                    ))
                                    .when(!compact, |el| {
                                        el.child(tab_pill(
                                            "tab-wt",
                                            "Worktrees".into(),
                                            SheetTab::Worktrees,
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .id("sheet-expand-btn")
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .text_color(Theme::muted())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.inspector_full = !this.inspector_full;
                                            this.sync_child_views(cx);
                                            cx.notify();
                                        }),
                                    )
                                    .child(if self.inspector_full { "⤡" } else { "⤢" }),
                            )
                            .child(
                                div()
                                    .id("sheet-close-btn")
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(7.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .text_color(Theme::muted())
                                    .cursor_pointer()
                                    .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.inspector_open = false;
                                            this.inspector_full = false;
                                            this.sync_child_views(cx);
                                            cx.notify();
                                        }),
                                    )
                                    .child("✕"),
                            ),
                    ),
            )
            .when_some(banner, |el, b| el.child(b))
            .child(body)
            .when(show_sheet_reply, |el| {
                el.child(
                    div()
                        .px(px(if compact { 12.0 } else { 18.0 }))
                        .py(px(if compact { 8.0 } else { 12.0 }))
                        .border_t_1()
                        .border_color(Theme::border_soft())
                        .child(
                            div()
                                .h(px(if compact { 38.0 } else { 42.0 }))
                                .rounded(px(20.0))
                                .bg(Theme::surface())
                                .border_1()
                                .border_color(Theme::border())
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(div().flex_1().min_w(px(0.0)).child(self.sheet_composer.clone()))
                                .child(
                                    div()
                                        .id("sheet-send-btn")
                                        .w(px(26.0))
                                        .h(px(26.0))
                                        .rounded(px(13.0))
                                        .flex_shrink_0()
                                        .bg(Theme::send_bg())
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(Theme::send_fg())
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                let text = this.sheet_composer.read(cx).value().to_string();
                                                this.submit_prompt(text, true, cx);
                                            }),
                                        )
                                        .child("↑"),
                                ),
                        ),
                )
            })
    }

    fn render_project_dropdown(&self, is_portrait: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects = self.unique_projects();
        let all_active = self.project_filter.is_none();
        let left_offset = if self.sidebar_open && !is_portrait {
            px(14.0)
        } else {
            px(54.0)
        };

        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        rows.push(
            div()
                .id("pdrop-all")
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(if all_active { Theme::surface() } else { Theme::chrome() })
                .hover(|s| s.bg(Theme::hover()))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.set_project_filter(None, cx);
                    }),
                )
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(Theme::text())
                        .child("All ponds"),
                )
                .into_any_element(),
        );

        for (i, (name, cnt, has_needs, has_ready)) in projects.into_iter().enumerate() {
            let active = self.project_filter.as_deref() == Some(name.as_str());
            let name_c = name.clone();
            rows.push(
                div()
                    .id(SharedString::from(format!("pdrop-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .bg(if active { Theme::surface() } else { Theme::chrome() })
                    .hover(|s| s.bg(Theme::hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_project_filter(Some(name_c.clone()), cx);
                        }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(if active {
                                gpui::FontWeight::MEDIUM
                            } else {
                                gpui::FontWeight::NORMAL
                            })
                            .text_color(Theme::text())
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(has_needs || has_ready, |el| {
                                el.child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded(px(3.0))
                                        .bg(if has_needs {
                                            Theme::blocked()
                                        } else {
                                            Theme::ready()
                                        }),
                                )
                            })
                            .child(div().text_xs().text_color(Theme::dim()).child(format!("{cnt}"))),
                    )
                    .into_any_element(),
            );
        }

        div()
            .id("project-dropdown")
            .absolute()
            .top(px(52.0))
            .left(left_offset)
            .w(px(250.0))
            .max_h(px(320.0))
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(Theme::chrome())
            .border_1()
            .border_color(Theme::border())
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows)
    }

    fn render_spawn_popover(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items = [
            ("claude", "Claude Code", "Start Claude in this project"),
            ("codex", "Codex CLI", "Start Codex in this project"),
            ("gemini", "Gemini CLI", "Start Gemini in this project"),
            ("", "Shell", "Open a terminal in this project"),
        ];
        let rows: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(i, (cmd, title, desc))| {
                div()
                    .id(SharedString::from(format!("spawn-opt-{i}")))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(Theme::hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.spawn_in_active_project(cmd, cx);
                        }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(Theme::text())
                            .child(title),
                    )
                    .child(div().text_size(px(11.0)).text_color(Theme::dim()).child(desc))
            })
            .collect();

        div()
            .id("spawn-popover")
            .absolute()
            .top(px(54.0))
            .left(px(16.0))
            .w(px(224.0))
            .p(px(6.0))
            .rounded(px(12.0))
            .bg(Theme::chrome())
            .border_1()
            .border_color(Theme::border())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(rows)
    }
}

impl Render for ShoalWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width).max(320.0);
        let vp_h = f32::from(vp.height).max(320.0);
        let is_portrait = vp_h > vp_w * 1.05 || vp_w < 760.0;

        // Compute dynamic safe water insets so koi & Style B pixel cast never sit behind chrome
        let mut top_safe_px = 58.0f32;
        let mut bottom_safe_px = 185.0f32;
        if is_portrait {
            if self.sidebar_open {
                top_safe_px = match self.portrait_nav_mode {
                    PortraitNavMode::SlimRibbon => 94.0,
                    PortraitNavMode::TopTray => 220.0,
                };
            }
            if self.inspector_open && !self.inspector_full {
                match self.portrait_insp_mode {
                    PortraitInspectorMode::PeekBottom => {
                        bottom_safe_px = (vp_h * 0.34).clamp(260.0, 380.0);
                    }
                    PortraitInspectorMode::FloatingCard => {
                        bottom_safe_px = (vp_h * 0.42).clamp(290.0, 420.0);
                    }
                    PortraitInspectorMode::TopSheet => {
                        top_safe_px += (vp_h * 0.30).clamp(225.0, 330.0);
                    }
                }
            }
        }
        self.stage
            .update(cx, |st, _| st.set_safe_insets(top_safe_px, bottom_safe_px));

        let show_bottom_dock = !self.inspector_open
            || (is_portrait
                && !self.inspector_full
                && self.portrait_insp_mode == PortraitInspectorMode::TopSheet);

        if self.pending_focus_chat && self.inspector_open && !self.show_palette {
            self.pending_focus_chat = false;
            if self.sheet_tab == SheetTab::Terminal {
                let fh = self.terminal_view.read(cx).focus_handle();
                window.focus(&fh);
                self.terminal_view.read(cx).notify_focused(true);
            } else {
                let fh = if is_portrait
                    && !self.inspector_full
                    && self.portrait_insp_mode == PortraitInspectorMode::TopSheet
                {
                    self.pond_composer.read(cx).focus_handle()
                } else {
                    self.sheet_composer.read(cx).focus_handle()
                };
                window.focus(&fh);
            }
        }

        div()
            .id("shoal-root")
            .relative()
            .flex()
            .size_full()
            .bg(Theme::bg())
            .text_color(Theme::text())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_global_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.show_project_menu || this.show_spawn_menu {
                        this.show_project_menu = false;
                        this.show_spawn_menu = false;
                        cx.notify();
                    }
                }),
            )
            // Landscape-only docked Left Sidebar
            .when(self.sidebar_open && !is_portrait, |el| {
                el.child(self.render_sidebar(cx))
            })
            // Main Full-Bleed Pond Stage + Adaptive Chrome
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    // 100% Full-bleed Volumetric ASCII Koi Pond + Style B Pixel Sprites
                    .child(self.stage.clone())
                    // Minimal Floating Top Header
                    .child(self.render_floating_header(is_portrait, cx))
                    // Slim Portrait Navigation (Ribbon or Top Tray)
                    .when(self.sidebar_open && is_portrait && !self.inspector_full, |el| {
                        el.child(self.render_portrait_nav(cx))
                    })
                    // Lacquered Inkstone Scroll Colophon Dock + Voice Composer Pill
                    .when(show_bottom_dock, |el| el.child(self.render_floating_bottom(cx)))
                    // Project dropdown
                    .when(self.show_project_menu, |el| {
                        el.child(self.render_project_dropdown(is_portrait, cx))
                    })
                    // Adaptive Agent Inspector Sheet
                    .when(self.inspector_open, |el| {
                        el.child(self.render_inspector_sheet(is_portrait, vp_h, cx))
                    }),
            )
            .when(self.show_spawn_menu, |el| el.child(self.render_spawn_popover(cx)))
            .when(self.show_palette, |el| el.child(self.palette.clone()))
    }
}
