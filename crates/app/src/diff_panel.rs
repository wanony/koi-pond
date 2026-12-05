use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use gpui::{
    Context, Entity, EventEmitter, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use herdr_client::git::{
    PrListResult, PrLoadState, RepoSummary, WorktreeEntry, git_commit_all, inspect_repo,
    list_worktrees, load_file_diff, load_pull_requests,
};
use herdr_client::HerdrClient;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectorTab {
    Changes,
    PullRequests,
    Worktrees,
}

#[derive(Debug, Clone)]
pub enum DiffPanelEvent {
    SpawnInWorktree { folder: String, machine: Option<String> },
    RepoMutated { cwd: String, machine: Option<String> },
}

struct PanelData {
    cwd: String,
    machine: Option<String>,
    repo: Option<RepoSummary>,
    selected_file: Option<String>,
    diff_lines: Vec<String>,
    prs: PrListResult,
    worktrees: Vec<WorktreeEntry>,
    loading: bool,
    status_note: Option<String>,
    generation: u64,
}

impl Default for PanelData {
    fn default() -> Self {
        Self {
            cwd: String::new(),
            machine: None,
            repo: None,
            selected_file: None,
            diff_lines: Vec::new(),
            prs: PrListResult {
                state: PrLoadState::Loading,
                repo: None,
                items: Vec::new(),
            },
            worktrees: Vec::new(),
            loading: false,
            status_note: None,
            generation: 0,
        }
    }
}

/// Clean Git Changes / Diff / Pull Requests / Worktrees body rendered inside the unified Agent Inspector Sheet.
pub struct DiffPanelView {
    rt: tokio::runtime::Handle,
    tab: InspectorTab,
    data: Arc<Mutex<PanelData>>,
    dirty: Arc<AtomicBool>,
    client: Option<HerdrClient>,
    commit_input: Entity<TextInput>,
    committing: bool,
}

impl EventEmitter<DiffPanelEvent> for DiffPanelView {}

impl DiffPanelView {
    pub fn new(rt: tokio::runtime::Handle, cx: &mut Context<Self>) -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let dirty_poll = Arc::clone(&dirty);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                if dirty_poll.swap(false, Ordering::Relaxed)
                    && this.update(cx, |_view, cx| cx.notify()).is_err()
                {
                    break;
                }
            }
        })
        .detach();

        let commit_input = cx.new(|cx| TextInput::new("Commit message…", cx));
        cx.subscribe(&commit_input, |this, _input, ev: &TextInputEvent, cx| {
            if let TextInputEvent::Submit(msg) = ev {
                this.commit_changes(msg.clone(), cx);
            }
        })
        .detach();

        Self {
            rt,
            tab: InspectorTab::Changes,
            data: Arc::new(Mutex::new(PanelData::default())),
            dirty,
            client: None,
            commit_input,
            committing: false,
        }
    }

    pub fn set_tab(&mut self, tab: InspectorTab, cx: &mut Context<Self>) {
        self.tab = tab;
        cx.notify();
    }

    pub fn set_client(&mut self, client: Option<HerdrClient>) {
        self.client = client;
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let d = self.data.lock();
        (
            d.repo.as_ref().map(|r| r.changed_files.len()).unwrap_or(0),
            d.prs.items.len(),
            d.worktrees.len(),
        )
    }

    pub fn set_target(
        &mut self,
        cwd: String,
        machine: Option<String>,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        let norm = cwd.trim().replace('\\', "/").trim_end_matches('/').to_string();
        let needs_load = {
            let mut d = self.data.lock();
            if !force && d.cwd == norm && d.machine == machine && (d.repo.is_some() || d.loading) {
                false
            } else {
                d.generation += 1;
                d.cwd = norm.clone();
                d.machine = machine.clone();
                d.loading = true;
                d.status_note = None;
                if !force {
                    d.selected_file = None;
                    d.diff_lines.clear();
                    d.prs = PrListResult {
                        state: PrLoadState::Loading,
                        repo: None,
                        items: Vec::new(),
                    };
                    d.worktrees.clear();
                }
                true
            }
        };
        if !needs_load {
            return;
        }
        cx.notify();
        self.spawn_reload();
    }

    fn spawn_reload(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (cwd, machine, gen_id) = {
            let d = self.data.lock();
            (d.cwd.clone(), d.machine.clone(), d.generation)
        };
        if cwd.is_empty() {
            let mut d = self.data.lock();
            d.loading = false;
            d.repo = None;
            self.dirty.store(true, Ordering::Relaxed);
            return;
        }
        let data_arc = Arc::clone(&self.data);
        let dirty = Arc::clone(&self.dirty);

        self.rt.spawn(async move {
            let repo = inspect_repo(&client, &cwd, machine.as_deref())
                .await
                .ok()
                .flatten();
            let first_file = repo.as_ref().and_then(|r| {
                r.changed_files
                    .first()
                    .map(|f| (r.toplevel.clone(), f.path.clone(), f.untracked))
            });

            let first_diff = if let Some((root, path, untracked)) = first_file.clone() {
                load_file_diff(&client, &root, &path, untracked, machine.as_deref())
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };

            let repo_root = repo.as_ref().map(|r| r.toplevel.clone());
            {
                let mut d = data_arc.lock();
                if d.generation != gen_id {
                    return;
                }
                d.repo = repo;
                d.loading = false;
                if let Some((_, path, _)) = first_file {
                    d.selected_file = Some(path);
                    d.diff_lines = first_diff;
                } else {
                    d.selected_file = None;
                    d.diff_lines.clear();
                }
            }
            dirty.store(true, Ordering::Relaxed);

            if let Some(root) = repo_root {
                let (prs, wts) = tokio::join!(
                    load_pull_requests(&client, &root, machine.as_deref()),
                    list_worktrees(&client, &root, machine.as_deref()),
                );
                let mut d = data_arc.lock();
                if d.generation == gen_id {
                    d.prs = prs;
                    d.worktrees = wts.unwrap_or_default();
                    dirty.store(true, Ordering::Relaxed);
                }
            } else {
                let mut d = data_arc.lock();
                if d.generation == gen_id {
                    d.prs = PrListResult {
                        state: PrLoadState::Unavailable("Not a git repository".into()),
                        repo: None,
                        items: Vec::new(),
                    };
                    dirty.store(true, Ordering::Relaxed);
                }
            }
        });
    }

    fn select_file(&mut self, path: String, untracked: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let (root, machine, gen_id) = {
            let mut d = self.data.lock();
            d.selected_file = Some(path.clone());
            d.diff_lines = vec!["Loading diff…".into()];
            let root = d.repo.as_ref().map(|r| r.toplevel.clone());
            (root, d.machine.clone(), d.generation)
        };
        cx.notify();
        let Some(root) = root else { return };
        let data_arc = Arc::clone(&self.data);
        let dirty = Arc::clone(&self.dirty);
        self.rt.spawn(async move {
            let lines = load_file_diff(&client, &root, &path, untracked, machine.as_deref())
                .await
                .unwrap_or_else(|e| vec![format!("Failed to load diff: {e}")]);
            let mut d = data_arc.lock();
            if d.generation == gen_id && d.selected_file.as_deref() == Some(path.as_str()) {
                d.diff_lines = lines;
                dirty.store(true, Ordering::Relaxed);
            }
        });
    }

    fn commit_changes(&mut self, msg: String, cx: &mut Context<Self>) {
        let trimmed = msg.trim().to_string();
        if trimmed.is_empty() || self.committing {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let (root, machine, cwd) = {
            let d = self.data.lock();
            let root = d.repo.as_ref().map(|r| r.toplevel.clone());
            (root, d.machine.clone(), d.cwd.clone())
        };
        let Some(root) = root else { return };
        self.committing = true;
        self.data.lock().status_note = Some("Committing…".into());
        cx.notify();

        let data_arc = Arc::clone(&self.data);
        let dirty = Arc::clone(&self.dirty);
        let rt = self.rt.clone();
        let input_entity = self.commit_input.clone();

        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move { git_commit_all(&client, &root, &trimmed, machine.as_deref()).await })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.committing = false;
                match result {
                    Ok(Ok(())) => {
                        input_entity.update(cx, |inp, cx| inp.clear(cx));
                        data_arc.lock().status_note = Some("Committed cleanly.".into());
                        let m = data_arc.lock().machine.clone();
                        cx.emit(DiffPanelEvent::RepoMutated {
                            cwd: cwd.clone(),
                            machine: m.clone(),
                        });
                        view.set_target(cwd, m, true, cx);
                    }
                    Ok(Err(e)) => {
                        data_arc.lock().status_note = Some(format!("{e}"));
                    }
                    Err(e) => {
                        data_arc.lock().status_note = Some(format!("Commit error: {e}"));
                    }
                }
                dirty.store(true, Ordering::Relaxed);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_url_in_browser(url: &str) {
        if !url.starts_with("https://github.com/") {
            return;
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", url])
                .spawn();
        }
        #[cfg(not(windows))]
        {
            let _ = std::process::Command::new("open").arg(url).spawn();
        }
    }
}

impl Render for DiffPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = {
            let d = self.data.lock();
            (
                d.repo.clone(),
                d.selected_file.clone(),
                d.diff_lines.clone(),
                d.prs.clone(),
                d.worktrees.clone(),
                d.loading,
                d.status_note.clone(),
                d.cwd.clone(),
                d.machine.clone(),
            )
        };
        let (repo, selected_file, diff_lines, prs, worktrees, loading, status_note, cwd, machine) =
            snap;

        let file_count = repo.as_ref().map(|r| r.changed_files.len()).unwrap_or(0);

        match self.tab {
            InspectorTab::Changes => {
                let repo_bar = repo.as_ref().map(|r| {
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(16.0))
                        .py(px(10.0))
                        .text_xs()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::text())
                                        .child(r.repo_name.clone()),
                                )
                                .child(
                                    div()
                                        .font_family(Theme::mono_font())
                                        .text_color(Theme::accent())
                                        .child(r.branch.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .font_family(Theme::mono_font())
                                        .child(div().text_color(Theme::add_fg()).child(format!("+{}", r.total_add)))
                                        .child(div().text_color(Theme::del_fg()).child(format!("-{}", r.total_del))),
                                )
                                .child(
                                    div()
                                        .id("diff-refresh-btn")
                                        .px(px(6.0))
                                        .py(px(2.0))
                                        .rounded(px(6.0))
                                        .text_color(Theme::muted())
                                        .cursor_pointer()
                                        .hover(|s| s.bg(Theme::hover()).text_color(Theme::text()))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.set_target(cwd.clone(), machine.clone(), true, cx);
                                            }),
                                        )
                                        .child("Refresh"),
                                ),
                        )
                });

                let file_rows: Vec<_> = repo
                    .as_ref()
                    .map(|r| {
                        r.changed_files
                            .iter()
                            .enumerate()
                            .map(|(idx, f)| {
                                let is_sel = selected_file.as_deref() == Some(f.path.as_str());
                                let st_color = match f.status {
                                    'A' => Theme::add_fg(),
                                    'D' | 'U' => Theme::del_fg(),
                                    _ => Theme::ready(),
                                };
                                let path_c = f.path.clone();
                                let untracked = f.untracked;
                                div()
                                    .id(SharedString::from(format!("diff-file-{idx}")))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(8.0))
                                    .cursor_pointer()
                                    .bg(if is_sel { Theme::surface() } else { Theme::chrome() })
                                    .hover(|s| s.bg(Theme::hover()))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.select_file(path_c.clone(), untracked, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .w(px(14.0))
                                            .font_family(Theme::mono_font())
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(st_color)
                                            .child(f.status.to_string()),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_xs()
                                            .text_color(Theme::text())
                                            .child(f.path.clone()),
                                    )
                                    .when(f.add > 0, |el| {
                                        el.child(
                                            div()
                                                .font_family(Theme::mono_font())
                                                .text_xs()
                                                .text_color(Theme::add_fg())
                                                .child(format!("+{}", f.add)),
                                        )
                                    })
                                    .when(f.del > 0, |el| {
                                        el.child(
                                            div()
                                                .font_family(Theme::mono_font())
                                                .text_xs()
                                                .text_color(Theme::del_fg())
                                                .child(format!("-{}", f.del)),
                                        )
                                    })
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                let diff_view_rows: Vec<_> = diff_lines
                    .iter()
                    .take(260)
                    .map(|line| {
                        let (bg_c, fg_c) = if line.starts_with("@@") {
                            (Theme::surface(), Theme::accent())
                        } else if line.starts_with('+') {
                            (Theme::add_bg(), Theme::add_fg())
                        } else if line.starts_with('-') {
                            (Theme::del_bg(), Theme::del_fg())
                        } else {
                            (Theme::bg(), Theme::muted())
                        };
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(1.5))
                            .bg(bg_c)
                            .text_color(fg_c)
                            .font_family(Theme::mono_font())
                            .text_size(px(11.5))
                            .whitespace_nowrap()
                            .child(if line.is_empty() {
                                " ".to_string()
                            } else {
                                line.clone()
                            })
                    })
                    .collect();

                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .min_h(px(0.0))
                    .when_some(repo_bar, |el, bar| el.child(bar))
                    .child(
                        div()
                            .id("changes-file-scroll")
                            .max_h(px(180.0))
                            .min_h(px(56.0))
                            .overflow_y_scroll()
                            .px(px(12.0))
                            .pb(px(10.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(file_rows)
                            .when(file_count == 0, |el| {
                                el.child(
                                    div()
                                        .p(px(10.0))
                                        .text_xs()
                                        .text_color(Theme::dim())
                                        .child(if loading {
                                            "Scanning git changes…"
                                        } else if repo.is_none() {
                                            "Selected session is not inside a git repository."
                                        } else {
                                            "Working tree clean — no uncommitted changes."
                                        }),
                                )
                            }),
                    )
                    .when(file_count > 0, |el| {
                        el.child(
                            div()
                                .id("changes-diff-scroll")
                                .flex_1()
                                .min_h(px(0.0))
                                .mx(px(16.0))
                                .mb(px(12.0))
                                .rounded(px(12.0))
                                .border_1()
                                .border_color(Theme::border_soft())
                                .overflow_y_scroll()
                                .overflow_x_hidden()
                                .bg(Theme::bg())
                                .py(px(6.0))
                                .children(diff_view_rows),
                        )
                    })
                    .when_some(status_note, |el, note| {
                        el.child(
                            div()
                                .px(px(16.0))
                                .pb(px(6.0))
                                .text_xs()
                                .text_color(Theme::accent())
                                .child(note),
                        )
                    })
                    .when(file_count > 0, |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .px(px(16.0))
                                .pb(px(12.0))
                                .child(div().flex_1().min_w(px(0.0)).child(self.commit_input.clone()))
                                .child(
                                    div()
                                        .id("commit-btn")
                                        .px(px(14.0))
                                        .h(px(32.0))
                                        .flex()
                                        .items_center()
                                        .rounded(px(10.0))
                                        .bg(Theme::send_bg())
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(Theme::send_fg())
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.9))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                let msg = this.commit_input.read(cx).value().to_string();
                                                this.commit_changes(msg, cx);
                                            }),
                                        )
                                        .child(if self.committing { "…" } else { "Commit" }),
                                ),
                        )
                    })
                    .into_any_element()
            }
            InspectorTab::PullRequests => {
                let pr_rows: Vec<_> = prs
                    .items
                    .iter()
                    .map(|pr| {
                        let url = pr.url.clone();
                        let fg = Theme::pr_fg(pr.state);
                        div()
                            .id(SharedString::from(format!("pr-row-{}", pr.number)))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(Theme::bg())
                            .border_1()
                            .border_color(Theme::border_soft())
                            .cursor_pointer()
                            .hover(|s| s.bg(Theme::hover()))
                            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                Self::open_url_in_browser(&url);
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(Theme::mono_font())
                                            .text_xs()
                                            .text_color(Theme::dim())
                                            .child(format!("#{}", pr.number)),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(pr.state.label()),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(Theme::text())
                                    .child(pr.title.clone()),
                            )
                    })
                    .collect();

                div()
                    .id("prs-scroll")
                    .size_full()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(pr_rows)
                    .when(prs.items.is_empty(), |el| {
                        let msg = match &prs.state {
                            PrLoadState::Loading => "Checking GitHub PRs…".to_string(),
                            PrLoadState::Ready => "No open pull requests.".to_string(),
                            PrLoadState::Unavailable(why) => why.clone(),
                        };
                        el.child(div().p(px(8.0)).text_xs().text_color(Theme::dim()).child(msg))
                    })
                    .into_any_element()
            }
            InspectorTab::Worktrees => {
                let wt_rows: Vec<_> = worktrees
                    .iter()
                    .enumerate()
                    .map(|(i, wt)| {
                        let path = wt.path.clone();
                        let m = self.data.lock().machine.clone();
                        div()
                            .id(SharedString::from(format!("wt-row-{i}")))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(12.0))
                            .rounded(px(12.0))
                            .bg(Theme::bg())
                            .border_1()
                            .border_color(Theme::border_soft())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(Theme::mono_font())
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(Theme::accent())
                                            .child(
                                                wt.branch
                                                    .clone()
                                                    .unwrap_or_else(|| "(detached)".into()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("wt-spawn-{i}")))
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded(px(8.0))
                                            .bg(Theme::surface())
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(Theme::text())
                                            .cursor_pointer()
                                            .hover(|s| s.bg(Theme::hover()))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |_, _, _, cx| {
                                                    cx.emit(DiffPanelEvent::SpawnInWorktree {
                                                        folder: path.clone(),
                                                        machine: m.clone(),
                                                    });
                                                }),
                                            )
                                            .child("+ Agent"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(Theme::dim())
                                    .child(wt.path.clone()),
                            )
                    })
                    .collect();

                div()
                    .id("wts-scroll")
                    .size_full()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .p(px(16.0))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(wt_rows)
                    .when(worktrees.is_empty(), |el| {
                        el.child(
                            div()
                                .p(px(8.0))
                                .text_xs()
                                .text_color(Theme::dim())
                                .child("No git worktrees detected for this folder."),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}
