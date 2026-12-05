use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::Theme;
use gpui::{
    Context, Entity, EventEmitter, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use herdr_client::WorkspaceSnapshot;
use std::sync::Arc;
use voice::VoicePersona;

#[derive(Debug, Clone)]
pub enum PaletteAction {
    SelectTerminal(String),
    JumpNextNeedsYou,
    JumpNextReady,
    ToggleSidebar,
    CycleWaterTheme,
    CycleWeather,
    ToggleSceneStyle,
    CycleCastPreset,
    CycleVoicePersona,
    SelectVoicePersona(String),
    ToggleVoiceCastMode,
    ReloadVoices,
    ToggleVoiceListen,
    ToggleAutoSpeak,
    ReadSelectedSummary,
    CyclePortraitInspector,
    CyclePortraitNav,
    TogglePondScope,
    SpawnAgent { command: String },
    Close,
}

#[derive(Clone)]
struct PaletteItem {
    title: String,
    subtitle: String,
    badge: String,
    badge_fg: gpui::Rgba,
    action: PaletteAction,
}

pub struct PaletteView {
    input: Entity<TextInput>,
    query: String,
    selected_idx: usize,
    snapshot: Arc<WorkspaceSnapshot>,
    personas: Vec<VoicePersona>,
    cast_mode: bool,
    tts_label: &'static str,
}

impl EventEmitter<PaletteAction> for PaletteView {}

impl PaletteView {
    pub fn new(snapshot: Arc<WorkspaceSnapshot>, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Search agents, projects, or actions…", cx).borderless());
        cx.subscribe(&input, |this, _, ev: &TextInputEvent, cx| match ev {
            TextInputEvent::Changed(q) => {
                this.query = q.clone();
                this.selected_idx = 0;
                cx.notify();
            }
            TextInputEvent::Submit(_) => {
                let items = this.filtered_items();
                if let Some(item) = items.get(this.selected_idx) {
                    cx.emit(item.action.clone());
                } else {
                    cx.emit(PaletteAction::Close);
                }
            }
            TextInputEvent::Escape => {
                cx.emit(PaletteAction::Close);
            }
            TextInputEvent::ArrowUp => {
                let len = this.filtered_items().len();
                if len > 0 {
                    this.selected_idx = (this.selected_idx + len - 1) % len;
                    cx.notify();
                }
            }
            TextInputEvent::ArrowDown => {
                let len = this.filtered_items().len();
                if len > 0 {
                    this.selected_idx = (this.selected_idx + 1) % len;
                    cx.notify();
                }
            }
        })
        .detach();

        Self {
            input,
            query: String::new(),
            selected_idx: 0,
            snapshot,
            personas: Vec::new(),
            cast_mode: false,
            tts_label: "auto",
        }
    }

    pub fn open_with(
        &mut self,
        snapshot: Arc<WorkspaceSnapshot>,
        personas: Vec<VoicePersona>,
        cast_mode: bool,
        tts_label: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.snapshot = snapshot;
        self.personas = personas;
        self.cast_mode = cast_mode;
        self.tts_label = tts_label;
        self.query.clear();
        self.selected_idx = 0;
        self.input.update(cx, |inp, cx| inp.clear(cx));
        let fh = self.input.read(cx).focus_handle();
        window.focus(&fh);
        cx.notify();
    }

    fn filtered_items(&self) -> Vec<PaletteItem> {
        let kb = Theme::shortcut_label("B");
        let cur_theme = Theme::water_theme();
        let mut all = vec![
            PaletteItem {
                title: format!("Switch Water Theme (current: {})", cur_theme.label()),
                subtitle: "Cycle Moonlit Jade → Midnight Indigo → Bamboo Lagoon → Inkstone".into(),
                badge: cur_theme.seal().into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::CycleWaterTheme,
            },
            PaletteItem {
                title: "Cycle Rain & Weather (Gentle Rain → Courtyard Rain → Clear Night)".into(),
                subtitle: "Toggle slanted raindrop streaks and reactive ASCII water ripples".into(),
                badge: "雨".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::CycleWeather,
            },
            PaletteItem {
                title: "Cycle Xiyouji Cast (All 5 → Wukong + Bajie → Pads Only)".into(),
                subtitle: "Choose which Journey to the West pixel characters appear in the pond".into(),
                badge: "Pond".into(),
                badge_fg: Theme::ready(),
                action: PaletteAction::CycleCastPreset,
            },
            PaletteItem {
                title: format!(
                    "Toggle Xiyouji Voice Cast Mode ({})",
                    if self.cast_mode { "ON" } else { "OFF" }
                ),
                subtitle: "Wukong speaks blockers · Bajie speaks ready turns · Sanzang speaks briefings"
                    .into(),
                badge: "西".into(),
                badge_fg: Theme::ready(),
                action: PaletteAction::ToggleVoiceCastMode,
            },
            PaletteItem {
                title: format!("Cycle Voice Persona & Preview (engine: {})", self.tts_label),
                subtitle: "Switch Sanctuary / Sun Wukong / Tang Sanzang / Zhu Bajie / custom voices"
                    .into(),
                badge: "音".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::CycleVoicePersona,
            },
            PaletteItem {
                title: "Reload Custom Voices (~/.config/shoal/voices.json)".into(),
                subtitle: "Pick up new custom personas, OpenAI/Gemini/ElevenLabs voices, or cloned .wav clips"
                    .into(),
                badge: "Voice".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::ReloadVoices,
            },
            PaletteItem {
                title: "Toggle Voice Input (Microphone)".into(),
                subtitle: "Start or stop push-to-talk voice commands and prompts".into(),
                badge: "Voice".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::ToggleVoiceListen,
            },
            PaletteItem {
                title: "Toggle Calm Spoken Summaries (Auto-Speak)".into(),
                subtitle: "Automatically speak short briefings when an agent blocks or finishes".into(),
                badge: "Voice".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::ToggleAutoSpeak,
            },
            PaletteItem {
                title: "Speak Selected Agent Summary Now".into(),
                subtitle: "Read the selected koi's rolling summary aloud".into(),
                badge: "Voice".into(),
                badge_fg: Theme::working(),
                action: PaletteAction::ReadSelectedSummary,
            },
            PaletteItem {
                title: format!("Toggle Navigation ({kb})"),
                subtitle: "Show or hide sidebar (landscape) or slim ribbon/tray (portrait)".into(),
                badge: "View".into(),
                badge_fg: Theme::muted(),
                action: PaletteAction::ToggleSidebar,
            },
            PaletteItem {
                title: "Cycle Portrait Inspector Style (Peek 30% → Float Card → Top 30%)".into(),
                subtitle: "Choose where the compact inspector appears on portrait displays".into(),
                badge: "Portrait".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::CyclePortraitInspector,
            },
            PaletteItem {
                title: "Cycle Portrait Nav Style (Slim Ribbon ↔ Top Tray)".into(),
                subtitle: "Switch between the 34px horizontal agent ribbon and compact top tray".into(),
                badge: "Portrait".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::CyclePortraitNav,
            },
            PaletteItem {
                title: "Jump to Next Needs-You Agent".into(),
                subtitle: format!("{} waiting for input", self.snapshot.needs_you.len()),
                badge: "Action".into(),
                badge_fg: Theme::blocked(),
                action: PaletteAction::JumpNextNeedsYou,
            },
            PaletteItem {
                title: "Jump to Next Ready Agent".into(),
                subtitle: format!("{} unread completed turns", self.snapshot.ready_for_review.len()),
                badge: "Action".into(),
                badge_fg: Theme::ready(),
                action: PaletteAction::JumpNextReady,
            },
            PaletteItem {
                title: "Toggle Pond Scope (Active Project ↔ All Ponds)".into(),
                subtitle: "Switch between your current project's koi or all agents globally".into(),
                badge: "Pond".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::TogglePondScope,
            },
            PaletteItem {
                title: "Switch Pond Scene (Koi Pond → Reef Sharks → Deck)".into(),
                subtitle: "Switch the ASCII art visualization engine".into(),
                badge: "Scene".into(),
                badge_fg: Theme::accent(),
                action: PaletteAction::ToggleSceneStyle,
            },
            PaletteItem {
                title: "New Agent: Claude Code".into(),
                subtitle: "Start Claude in the active project folder".into(),
                badge: "New".into(),
                badge_fg: Theme::working(),
                action: PaletteAction::SpawnAgent {
                    command: "claude".into(),
                },
            },
            PaletteItem {
                title: "New Agent: Codex CLI".into(),
                subtitle: "Start Codex in the active project folder".into(),
                badge: "New".into(),
                badge_fg: Theme::working(),
                action: PaletteAction::SpawnAgent {
                    command: "codex".into(),
                },
            },
            PaletteItem {
                title: "New Agent: Gemini CLI".into(),
                subtitle: "Start Gemini in the active project folder".into(),
                badge: "New".into(),
                badge_fg: Theme::working(),
                action: PaletteAction::SpawnAgent {
                    command: "gemini".into(),
                },
            },
            PaletteItem {
                title: "New Terminal Shell".into(),
                subtitle: "Start a shell in the active project folder".into(),
                badge: "New".into(),
                badge_fg: Theme::muted(),
                action: PaletteAction::SpawnAgent {
                    command: String::new(),
                },
            },
        ];

        for p in &self.personas {
            let clone_hint = if p.resolved_ref_audio().is_some() {
                " · cloned .wav active"
            } else {
                ""
            };
            all.push(PaletteItem {
                title: format!("Voice: {}", p.name),
                subtitle: format!("{}{clone_hint}", p.tagline),
                badge: p.seal.clone(),
                badge_fg: Theme::accent(),
                action: PaletteAction::SelectVoicePersona(p.id.clone()),
            });
        }

        let mut live_terms: Vec<_> = self
            .snapshot
            .terminals
            .values()
            .filter(|t| t.is_live())
            .collect();
        live_terms.sort_by_key(|t| (t.effective_state().priority_rank(), t.address.clone()));

        for t in live_terms {
            let st = t.effective_state();
            let headline = self
                .snapshot
                .contexts
                .get(&t.address)
                .map(|c| c.headline.clone())
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| t.project_name());
            all.push(PaletteItem {
                title: t.display_name(),
                subtitle: format!("{} · {}", t.project_name(), headline),
                badge: st.label().to_string(),
                badge_fg: Theme::state_fg(st),
                action: PaletteAction::SelectTerminal(t.address.clone()),
            });
        }

        let q = self.query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return all.into_iter().take(24).collect();
        }
        let tokens: Vec<&str> = q.split_whitespace().collect();
        all.into_iter()
            .filter(|item| {
                let hay = format!("{} {} {}", item.title, item.subtitle, item.badge)
                    .to_ascii_lowercase();
                tokens.iter().all(|tok| hay.contains(tok))
            })
            .take(24)
            .collect()
    }
}

impl Render for PaletteView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.filtered_items();
        let selected = self.selected_idx.min(items.len().saturating_sub(1));

        let rows: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let is_sel = i == selected;
                let action = item.action.clone();
                div()
                    .id(SharedString::from(format!("pal-item-{i}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(if is_sel { Theme::surface() } else { Theme::chrome() })
                    .hover(|s| s.bg(Theme::hover()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |_, _, _, cx| {
                            cx.emit(action.clone());
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(Theme::text())
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(item.title),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(Theme::dim())
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(item.subtitle),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(item.badge_fg)
                            .child(item.badge),
                    )
            })
            .collect();

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(gpui::Rgba {
                r: 0.05,
                g: 0.04,
                b: 0.04,
                a: 0.62,
            })
            .flex()
            .justify_center()
            .px(px(16.0))
            .pt(px(72.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(PaletteAction::Close)),
            )
            .child(
                div()
                    .id("palette-dialog")
                    .w_full()
                    .max_w(px(580.0))
                    .max_h(px(460.0))
                    .flex()
                    .flex_col()
                    .rounded(px(16.0))
                    .bg(Theme::chrome())
                    .border_1()
                    .border_color(Theme::border())
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(10.0))
                            .border_b_1()
                            .border_color(Theme::border_soft())
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .id("palette-list")
                            .flex_1()
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .p(px(8.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .children(rows),
                    )
                    .child(
                        div()
                            .px(px(16.0))
                            .py(px(8.0))
                            .border_t_1()
                            .border_color(Theme::border_soft())
                            .flex()
                            .justify_between()
                            .text_size(px(11.0))
                            .text_color(Theme::dim())
                            .child("↑↓ navigate · Enter run · Esc close")
                            .child(Theme::shortcut_label("K")),
                    ),
            )
    }
}
