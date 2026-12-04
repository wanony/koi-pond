use crate::diff_panel::{DiffPanelEvent, DiffPanelView, InspectorTab};
use crate::palette::{PaletteAction, PaletteView};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use ascii_engine::{AgentClicked, AsciiStageView, SceneAgent, SceneKind};
use gpui::{
    Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Render, SharedString, Window, div,
    prelude::*, px,
};
use herdr_client::{
    ActionEmphasis, AgentState, QuickAction, StoreCommand, Terminal, WorkspaceHandle,
    WorkspaceSnapshot,
};
use std::sync::Arc;
use term_view::TerminalView;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SheetTab {
    Terminal,
    Changes,
    PullRequests,
    Worktrees,
}

pub struct ShoalWorkspace {
    focus_handle: FocusHandle,
    store: WorkspaceHandle,
    snapshot: Arc<WorkspaceSnapshot>,
    /// `None` = All ponds, `Some(project_name)` = scoped cleanly to one project pond.
    project_filter: Option<String>,
    /// Hidden by default (ChatGPT Desktop style) so the koi pond fills the window.
    sidebar_open: bool,
    show_shells: bool,
    /// Opens cleanly on the right when clicking any koi, whisper card, or sidebar item.
    inspector_open: bool,
    /// `false` = 560px slide-over sheet (pond stays breathing on left), `true` = Full Focus view.
    inspector_full: bool,
    sheet_tab: SheetTab,
    show_project_menu: bool,
    show_spawn_menu: bool,
    show_palette: bool,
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

        let stage = cx.new(|_| AsciiStageView::new(SceneKind::Koi, Theme::scene_palette()));
        cx.subscribe(&stage, |this, _, ev: &AgentClicked, cx| {
            this.open_agent(ev.address.clone(), cx);
        })
        .detach();

        let terminal_view = cx.new(|cx| TerminalView::new(rt.clone(), cx));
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
            TextInput::new("Message this agent or drop a task into the pond…", cx).borderless()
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

        let store_poll = store.clone();
        cx.spawn(async move |this, cx| {
            let mut last_rev = 0u64;
            let mut last_client_connected = false;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                let snap = store_poll.snapshot();
                let client = store_poll.client();
                let connected = client.is_some();
                if snap.revision != last_rev || connected != last_client_connected {
                    last_rev = snap.revision;
                    last_client_connected = connected;
                    let ok = this
                        .update(cx, |view, cx| {
                            view.on_snapshot(snap, client, cx);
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
            project_filter: None,
            sidebar_open: false,
            show_shells: false,
            inspector_open: false,
            inspector_full: false,
            sheet_tab: SheetTab::Terminal,
            show_project_menu: false,
            show_spawn_menu: false,
            show_palette: false,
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

    fn toggle_color_theme(&mut self, cx: &mut Context<Self>) {
        Theme::toggle_mode();
        self.stage
            .update(cx, |st, cx| st.set_palette(Theme::scene_palette(), cx));
        self.terminal_view
            .update(cx, |tv, cx| tv.set_theme(Theme::term_theme(), cx));
        cx.notify();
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

        self.sync_child_views(cx);
        cx.notify();
    }

    fn open_agent(&mut self, address: String, cx: &mut Context<Self>) {
        self.selected = Some(address.clone());
        self.inspector_open = true;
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
            SheetTab::Terminal => {}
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
            .map(|n| format!("Message {n} or drop a task into the pond…"))
            .unwrap_or_else(|| "Drop a task into the pond…".into());
        let sheet_ph = sel_name
            .as_ref()
            .map(|n| format!("Message {n}…"))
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

        // Pause pond animation ONLY when covered 100% by Full Focus inspector
        let paused = self.inspector_open && self.inspector_full;
        self.stage.update(cx, |st, cx| {
            st.set_paused(paused, cx);
            st.sync_agents(scene_agents, cx);
        });
    }

    fn submit_prompt(&mut self, text: String, from_sheet: bool, cx: &mut Context<Self>) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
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
            PaletteAction::ToggleColorTheme => {
                self.toggle_color_theme(cx);
            }
            PaletteAction::ToggleSceneStyle => {
                self.stage.update(cx, |st, cx| {
                    let next = st.scene_kind().next();
                    st.set_scene(next, cx);
                });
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

    fn handle_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if ks.modifiers.control && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("k") {
            self.show_palette = !self.show_palette;
            self.show_project_menu = false;
            self.show_spawn_menu = false;
            if self.show_palette {
                let snap = self.snapshot.clone();
                self.palette
                    .update(cx, |pal, cx| pal.open_with(snap, window, cx));
            }
            cx.stop_propagation();
            cx.notify();
        } else if ks.modifiers.control && !ks.modifiers.shift && ks.key.eq_ignore_ascii_case("b") {
            self.sidebar_open = !self.sidebar_open;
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

    /// Collapsible ChatGPT Desktop style sidebar (hidden by default on launch).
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
                    AgentState::Blocked | AgentState::Error => Some("needs you"),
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

        div()
            .flex()
            .flex_col()
            .w(px(252.0))
            .h_full()
            .flex_shrink_0()
            .bg(Theme::chrome())
            .border_r_1()
            .border_color(Theme::border_soft())
            .p(px(12.0))
            // Top icons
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
            // Projects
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
                    .max_h(px(175.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .mb(px(14.0))
                    .children(proj_rows),
            )
            // Agents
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
            // Clean footer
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
                            .id("sb-theme-switch")
                            .cursor_pointer()
                            .hover(|s| s.text_color(Theme::text()))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.toggle_color_theme(cx)),
                            )
                            .child(if Theme::is_light() { "Dark" } else { "Light" }),
                    ),
            )
    }

    /// Minimal floating ChatGPT Desktop header resting lightly over the top of the pond.
    fn render_floating_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let project_label = self
            .project_filter
            .clone()
            .unwrap_or_else(|| "All ponds".into());
        let needs_n = self.snapshot.needs_you.len();
        let ready_n = self.snapshot.ready_for_review.len();
        let show_back = self.inspector_open && self.inspector_full;

        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(54.0))
            .px(px(16.0))
            .flex()
            .items_center()
            .justify_between()
            // Left cluster
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .when(!self.sidebar_open, |el| {
                        el.child(
                            div()
                                .id("hdr-open-sidebar")
                                .w(px(34.0))
                                .h(px(34.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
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
                                        this.sidebar_open = true;
                                        cx.notify();
                                    }),
                                )
                                .child("☰"),
                        )
                    })
                    .child(
                        div()
                            .id("hdr-project-pill")
                            .h(px(34.0))
                            .px(px(12.0))
                            .rounded(px(9.0))
                            .bg(Theme::glass())
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(13.5))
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
                            .child(project_label)
                            .child(div().text_xs().text_color(Theme::dim()).child("▾")),
                    )
                    .when(show_back, |el| {
                        el.child(
                            div()
                                .id("hdr-back-pond")
                                .h(px(34.0))
                                .px(px(12.0))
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
                                        this.sync_child_views(cx);
                                        cx.notify();
                                    }),
                                )
                                .child("← Back to Pond"),
                        )
                    }),
            )
            // Right cluster (hidden when slide-over inspector owns the right top corner)
            .when(!self.inspector_open, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(needs_n > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-needs-pill")
                                    .h(px(34.0))
                                    .px(px(11.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::blocked_bg())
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
                                    .child(format!(
                                        "{needs_n} {}",
                                        if needs_n == 1 { "needs you" } else { "need you" }
                                    )),
                            )
                        })
                        .when(ready_n > 0, |el| {
                            el.child(
                                div()
                                    .id("hdr-ready-pill")
                                    .h(px(34.0))
                                    .px(px(11.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::ready_bg())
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
                                .id("hdr-theme-btn")
                                .w(px(34.0))
                                .h(px(34.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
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
                                        this.toggle_color_theme(cx);
                                    }),
                                )
                                .child(if Theme::is_light() { "☾" } else { "☀" }),
                        )
                        .child(
                            div()
                                .id("hdr-cmd-btn")
                                .h(px(34.0))
                                .px(px(11.0))
                                .rounded(px(9.0))
                                .bg(Theme::glass())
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
                                        this.palette
                                            .update(cx, |pal, cx| pal.open_with(snap, window, cx));
                                        cx.notify();
                                    }),
                                )
                                .child("Ctrl K"),
                        ),
                )
            })
    }

    /// Floating bottom-center ChatGPT Desktop stack (Calm Attention Card + Centered Composer Pill).
    fn render_floating_bottom(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let urgent_addr = self
            .snapshot
            .needs_you
            .first()
            .or_else(|| self.snapshot.ready_for_review.first())
            .cloned();

        let attention_card = urgent_addr
            .and_then(|addr| self.snapshot.terminals.get(&addr))
            .map(|term| {
                let addr = term.address.clone();
                let st = term.effective_state();
                let is_blocked = st.needs_attention();
                let accent = Theme::state_fg(st);
                let summary = self
                    .snapshot
                    .contexts
                    .get(&addr)
                    .map(|c| c.headline.clone())
                    .filter(|h| !h.is_empty())
                    .unwrap_or_else(|| term.project_name());

                let primary_action = self
                    .snapshot
                    .contexts
                    .get(&addr)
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
                    });
                let primary_label = if is_blocked { "Approve" } else { "Mark Seen" };
                let addr_act = addr.clone();
                let addr_open = addr.clone();

                div()
                    .w(px(640.0))
                    .rounded(px(16.0))
                    .bg(Theme::glass())
                    .border_1()
                    .border_color(Theme::border())
                    .px(px(16.0))
                    .py(px(12.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(14.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .mt(px(5.0))
                                    .w(px(8.0))
                                    .h(px(8.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .bg(accent),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(Theme::text())
                                                    .child(term.display_name()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(Theme::dim())
                                                    .child(if is_blocked {
                                                        "Waiting for approval"
                                                    } else {
                                                        "Ready for review"
                                                    }),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Theme::muted())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(summary),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("float-primary-act")
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(9.0))
                                    .bg(if is_blocked { Theme::working() } else { Theme::ready() })
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(Theme::bg())
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.9))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.run_quick_action(
                                                &addr_act,
                                                primary_action.clone(),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(primary_label),
                            )
                            .child(
                                div()
                                    .id("float-open-act")
                                    .px(px(11.0))
                                    .py(px(6.0))
                                    .rounded(px(9.0))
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
                            ),
                    )
            });

        let selected_term = self
            .selected
            .as_ref()
            .and_then(|a| self.snapshot.terminals.get(a));
        let target_name = selected_term
            .map(|t| t.display_name())
            .unwrap_or_else(|| "Select agent".into());
        let target_dot = selected_term
            .map(|t| Theme::state_fg(t.effective_state()))
            .unwrap_or_else(Theme::dim);
        let target_addr_opt = self.selected.clone();

        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(22.0))
            .px(px(24.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.0))
            .when_some(attention_card, |el, card| el.child(card))
            // Centered ChatGPT Desktop style rounded Composer Pill
            .child(
                div()
                    .w(px(640.0))
                    .h(px(48.0))
                    .rounded(px(24.0))
                    .bg(Theme::glass())
                    .border_1()
                    .border_color(Theme::border())
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("pill-target-chip")
                            .h(px(30.0))
                            .px(px(10.0))
                            .rounded(px(15.0))
                            .bg(Theme::surface())
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .max_w(px(175.0))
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
                    .child(
                        div()
                            .id("pill-send-btn")
                            .w(px(32.0))
                            .h(px(32.0))
                            .rounded(px(16.0))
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

    /// Unified Clean ChatGPT-Desktop Style Agent Inspector Sheet (Slide-Over or Full Focus).
    fn render_inspector_sheet(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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

        let tab_pill = |id: &'static str, label: String, tab: SheetTab| {
            let active = self.sheet_tab == tab;
            div()
                .id(id)
                .px(px(10.0))
                .py(px(5.0))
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

        // Clean triage banner inside sheet (only for Needs You or Ready)
        let banner = addr_opt.as_ref().and_then(|addr| {
            let ctx = self.snapshot.contexts.get(addr)?;
            if !state.needs_attention() && state != AgentState::DoneUnread {
                return None;
            }
            let is_blocked = state.needs_attention();
            let lines: Vec<_> = ctx
                .snippet_lines
                .iter()
                .take(4)
                .map(|l| {
                    div()
                        .font_family("Consolas")
                        .text_xs()
                        .text_color(Theme::text())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(l.clone())
                })
                .collect();

            let btns: Vec<_> = ctx
                .quick_actions
                .iter()
                .take(3)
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
                        .px(px(10.0))
                        .py(px(5.0))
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
                    .mx(px(20.0))
                    .mt(px(14.0))
                    .px(px(14.0))
                    .py(px(11.0))
                    .rounded(px(12.0))
                    .bg(if is_blocked { Theme::blocked_bg() } else { Theme::ready_bg() })
                    .border_1()
                    .border_color(Theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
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
                                    .text_color(Theme::state_fg(state))
                                    .child(if is_blocked {
                                        "Waiting for approval"
                                    } else {
                                        "Ready for review"
                                    }),
                            )
                            .child(div().flex().items_center().gap(px(6.0)).children(btns)),
                    )
                    .child(div().flex().flex_col().gap(px(2.0)).children(lines)),
            )
        });

        let body = match self.sheet_tab {
            SheetTab::Terminal => div()
                .flex_1()
                .min_h(px(0.0))
                .mx(px(20.0))
                .my(px(14.0))
                .rounded(px(12.0))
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
            .top_0()
            .right_0()
            .bottom_0()
            .flex()
            .flex_col()
            .bg(Theme::chrome())
            .border_l_1()
            .border_color(Theme::border())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        sheet = if self.inspector_full {
            sheet.left_0()
        } else {
            sheet.w(px(580.0))
        };

        sheet
            // Header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(56.0))
                    .px(px(20.0))
                    .border_b_1()
                    .border_color(Theme::border_soft())
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_1()
                            .min_w(px(0.0))
                            .when(self.inspector_full, |el| {
                                el.child(
                                    div()
                                        .id("sheet-back-btn")
                                        .px(px(10.0))
                                        .py(px(5.0))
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
                                                this.sync_child_views(cx);
                                                cx.notify();
                                            }),
                                        )
                                        .child("← Pond"),
                                )
                            })
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded(px(5.0))
                                    .flex_shrink_0()
                                    .bg(Theme::state_fg(state)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(Theme::text())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(Theme::dim())
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(meta),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .p(px(2.0))
                                    .rounded(px(9.0))
                                    .bg(Theme::surface())
                                    .child(tab_pill("tab-term", "Terminal".into(), SheetTab::Terminal))
                                    .child(tab_pill(
                                        "tab-chg",
                                        if file_cnt > 0 {
                                            format!("Changes ({file_cnt})")
                                        } else {
                                            "Changes".into()
                                        },
                                        SheetTab::Changes,
                                    ))
                                    .child(tab_pill(
                                        "tab-pr",
                                        if pr_cnt > 0 {
                                            format!("PRs ({pr_cnt})")
                                        } else {
                                            "PRs".into()
                                        },
                                        SheetTab::PullRequests,
                                    ))
                                    .child(tab_pill("tab-wt", "Worktrees".into(), SheetTab::Worktrees)),
                            )
                            .child(
                                div()
                                    .id("sheet-expand-btn")
                                    .w(px(30.0))
                                    .h(px(30.0))
                                    .rounded(px(8.0))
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
                                    .w(px(30.0))
                                    .h(px(30.0))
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
                                            this.inspector_open = false;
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
            // Clean ChatGPT-style Reply Pill at bottom of sheet
            .child(
                div()
                    .px(px(20.0))
                    .py(px(14.0))
                    .border_t_1()
                    .border_color(Theme::border_soft())
                    .child(
                        div()
                            .h(px(44.0))
                            .rounded(px(22.0))
                            .bg(Theme::surface())
                            .border_1()
                            .border_color(Theme::border())
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().flex_1().min_w(px(0.0)).child(self.sheet_composer.clone()))
                            .child(
                                div()
                                    .id("sheet-send-btn")
                                    .w(px(28.0))
                                    .h(px(28.0))
                                    .rounded(px(14.0))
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
    }

    fn render_project_dropdown(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let projects = self.unique_projects();
        let all_active = self.project_filter.is_none();
        let left_offset = if self.sidebar_open { px(16.0) } else { px(58.0) };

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
            .top(px(54.0))
            .left(left_offset)
            .w(px(260.0))
            .max_h(px(340.0))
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            // Collapsible Left Sidebar (hidden by default!)
            .when(self.sidebar_open, |el| el.child(self.render_sidebar(cx)))
            // Main Full-Bleed Pond Stage + Floating ChatGPT Desktop Chrome
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    // 100% Full-bleed Volumetric ASCII Koi Pond
                    .child(self.stage.clone())
                    // Minimal Floating Top Header
                    .child(self.render_floating_header(cx))
                    // Floating Bottom-Center Attention Card + Composer Pill
                    .when(!self.inspector_open, |el| {
                        el.child(self.render_floating_bottom(cx))
                    })
                    // Project dropdown
                    .when(self.show_project_menu, |el| {
                        el.child(self.render_project_dropdown(cx))
                    })
                    // Unified Agent Inspector Sheet (Slide-Over or Full Focus)
                    .when(self.inspector_open, |el| {
                        el.child(self.render_inspector_sheet(cx))
                    }),
            )
            .when(self.show_spawn_menu, |el| el.child(self.render_spawn_popover(cx)))
            .when(self.show_palette, |el| el.child(self.palette.clone()))
    }
}
