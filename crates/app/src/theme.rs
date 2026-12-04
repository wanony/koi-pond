use ascii_engine::ScenePalette;
use gpui::{Rgba, rgb};
use herdr_client::{AgentState, ContextKind, PrReviewState};
use std::sync::atomic::{AtomicBool, Ordering};
use term_view::TermTheme;

static IS_LIGHT: AtomicBool = AtomicBool::new(false);

/// Live Gruvbox-Soft × Chinese Wu Xing pigment palette for both Soft Dark and Soft Light modes.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Theme;

#[allow(dead_code)]
impl Theme {
    pub fn is_light() -> bool {
        IS_LIGHT.load(Ordering::Relaxed)
    }

    pub fn toggle_mode() -> bool {
        let next = !Self::is_light();
        IS_LIGHT.store(next, Ordering::Relaxed);
        next
    }

    pub fn scene_palette() -> ScenePalette {
        if Self::is_light() {
            ScenePalette::gruvbox_light()
        } else {
            ScenePalette::gruvbox_dark()
        }
    }

    pub fn term_theme() -> TermTheme {
        if Self::is_light() {
            TermTheme::gruvbox_light()
        } else {
            TermTheme::gruvbox_dark()
        }
    }

    #[inline]
    fn pick(dark: u32, light: u32) -> Rgba {
        rgb(if Self::is_light() { light } else { dark })
    }

    pub fn bg() -> Rgba {
        Self::pick(0x282624, 0xf2e8cf)
    }

    pub fn chrome() -> Rgba {
        Self::pick(0x2d2a28, 0xebe0c4)
    }

    pub fn surface() -> Rgba {
        Self::pick(0x34302d, 0xe6dab8)
    }

    pub fn surface_alt() -> Rgba {
        Self::pick(0x302d2a, 0xede3c9)
    }

    pub fn glass() -> Rgba {
        if Self::is_light() {
            Rgba {
                r: 245.0 / 255.0,
                g: 237.0 / 255.0,
                b: 217.0 / 255.0,
                a: 0.94,
            }
        } else {
            Rgba {
                r: 45.0 / 255.0,
                g: 42.0 / 255.0,
                b: 40.0 / 255.0,
                a: 0.94,
            }
        }
    }

    pub fn hover() -> Rgba {
        Self::pick(0x3e3935, 0xdfd1ac)
    }

    pub fn selected() -> Rgba {
        Self::pick(0x3b3632, 0xe0d3b0)
    }

    pub fn border() -> Rgba {
        Self::pick(0x46403a, 0xd3c49f)
    }

    pub fn border_soft() -> Rgba {
        Self::pick(0x3a3531, 0xdfd2b1)
    }

    pub fn border_strong() -> Rgba {
        Self::pick(0x575049, 0xc2b28b)
    }

    pub fn text() -> Rgba {
        Self::pick(0xebdbb2, 0x3c3836)
    }

    pub fn muted() -> Rgba {
        Self::pick(0xbdae93, 0x665c54)
    }

    pub fn dim() -> Rgba {
        Self::pick(0x84786c, 0x8f8173)
    }

    pub fn send_bg() -> Rgba {
        Self::pick(0xebdbb2, 0x3c3836)
    }

    pub fn send_fg() -> Rgba {
        Self::pick(0x282624, 0xf2e8cf)
    }

    pub fn accent() -> Rgba {
        Self::pick(0x7daea3, 0x457b7a)
    }

    pub fn accent_bg() -> Rgba {
        Self::pick(0x2c3634, 0xdce6df)
    }

    // Fire · Cinnabar Vermilion (Needs You)
    pub fn blocked() -> Rgba {
        Self::pick(0xea6962, 0xbc3f2f)
    }

    pub fn blocked_bg() -> Rgba {
        Self::pick(0x3a2826, 0xf0d9ca)
    }

    // Earth · Imperial Ochre Gold (Ready)
    pub fn ready() -> Rgba {
        Self::pick(0xd8a657, 0xb57614)
    }

    pub fn ready_bg() -> Rgba {
        Self::pick(0x373023, 0xefe1be)
    }

    // Wood · Bamboo Jade (Working / Approve)
    pub fn working() -> Rgba {
        Self::pick(0x8ec07c, 0x427b58)
    }

    pub fn working_bg() -> Rgba {
        Self::pick(0x2a3529, 0xdbe6d5)
    }

    pub fn add_fg() -> Rgba {
        Self::working()
    }

    pub fn add_bg() -> Rgba {
        Self::working_bg()
    }

    pub fn del_fg() -> Rgba {
        Self::blocked()
    }

    pub fn del_bg() -> Rgba {
        Self::blocked_bg()
    }

    pub fn state_fg(state: AgentState) -> Rgba {
        match state {
            AgentState::Blocked | AgentState::Error => Self::blocked(),
            AgentState::DoneUnread => Self::ready(),
            AgentState::Working => Self::working(),
            AgentState::DoneRead => Self::muted(),
            AgentState::Idle | AgentState::Shell | AgentState::Finished => Self::dim(),
        }
    }

    pub fn state_bg(state: AgentState) -> Rgba {
        match state {
            AgentState::Blocked | AgentState::Error => Self::blocked_bg(),
            AgentState::DoneUnread => Self::ready_bg(),
            AgentState::Working => Self::working_bg(),
            _ => Self::surface(),
        }
    }

    pub fn context_fg(kind: ContextKind) -> Rgba {
        match kind {
            ContextKind::Permission | ContextKind::Question | ContextKind::Auth | ContextKind::Error => {
                Self::blocked()
            }
            ContextKind::ReadySummary => Self::ready(),
            ContextKind::WorkingActivity => Self::working(),
            ContextKind::Idle => Self::muted(),
        }
    }

    pub fn pr_fg(state: PrReviewState) -> Rgba {
        match state {
            PrReviewState::ChangesRequested => Self::blocked(),
            PrReviewState::AwaitingReview => Self::ready(),
            PrReviewState::Approved => Self::working(),
            PrReviewState::Open => Self::accent(),
            PrReviewState::Draft => Self::dim(),
        }
    }
}
