use ascii_engine::{ScenePalette, WaterTheme};
use gpui::{Modifiers, Rgba, rgb};
use herdr_client::{AgentState, ContextKind, PrReviewState};
use std::sync::atomic::{AtomicU8, Ordering};
use term_view::TermTheme;

static ACTIVE_WATER_THEME: AtomicU8 = AtomicU8::new(WaterTheme::MoonlitJade as u8);

/// Tranquil Dark Water Sanctuary themes (all dark-only so koi and pixel sprites glow cleanly).
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub struct Theme;

#[allow(dead_code)]
impl Theme {
    pub fn water_theme() -> WaterTheme {
        WaterTheme::from_u8(ACTIVE_WATER_THEME.load(Ordering::Relaxed))
    }

    pub fn cycle_water_theme() -> WaterTheme {
        let next = Self::water_theme().next();
        ACTIVE_WATER_THEME.store(next as u8, Ordering::Relaxed);
        next
    }

    pub fn scene_palette() -> ScenePalette {
        Self::water_theme().scene_palette()
    }

    pub fn term_theme() -> TermTheme {
        match Self::water_theme() {
            WaterTheme::MoonlitJade => TermTheme::moonlit_jade(),
            WaterTheme::MidnightIndigo => TermTheme::midnight_indigo(),
            WaterTheme::BambooLagoon => TermTheme::bamboo_lagoon(),
            WaterTheme::Inkstone => TermTheme::gruvbox_dark(),
        }
    }

    /// Crisp cross-platform monospace font family.
    pub fn mono_font() -> &'static str {
        #[cfg(target_os = "macos")]
        {
            "Menlo"
        }
        #[cfg(target_os = "windows")]
        {
            "Consolas"
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            "DejaVu Sans Mono"
        }
    }

    /// True if the primary platform command modifier is pressed (`Cmd` or `Ctrl` on macOS, `Ctrl` elsewhere).
    #[inline]
    pub fn is_cmd_modifier(mods: &Modifiers) -> bool {
        #[cfg(target_os = "macos")]
        {
            mods.platform || mods.control
        }
        #[cfg(not(target_os = "macos"))]
        {
            mods.control
        }
    }

    pub fn shortcut_label(key: &str) -> String {
        #[cfg(target_os = "macos")]
        {
            format!("⌘{key}")
        }
        #[cfg(not(target_os = "macos"))]
        {
            format!("Ctrl {key}")
        }
    }

    #[inline]
    fn pick(jade: u32, indigo: u32, lagoon: u32, inkstone: u32) -> Rgba {
        rgb(match Self::water_theme() {
            WaterTheme::MoonlitJade => jade,
            WaterTheme::MidnightIndigo => indigo,
            WaterTheme::BambooLagoon => lagoon,
            WaterTheme::Inkstone => inkstone,
        })
    }

    pub fn bg() -> Rgba {
        Self::pick(0x162225, 0x151b27, 0x16211c, 0x262422)
    }

    pub fn chrome() -> Rgba {
        Self::pick(0x1a282c, 0x1a2130, 0x1b2822, 0x2d2a28)
    }

    pub fn surface() -> Rgba {
        Self::pick(0x223338, 0x222b3d, 0x22322b, 0x34302d)
    }

    pub fn surface_alt() -> Rgba {
        Self::pick(0x1e2e32, 0x1e2636, 0x1e2d26, 0x302d2a)
    }

    pub fn seal_bg() -> Rgba {
        Self::pick(0x362224, 0x362028, 0x362322, 0x3a2321)
    }

    pub fn glass() -> Rgba {
        let (r, g, b) = match Self::water_theme() {
            WaterTheme::MoonlitJade => (24.0, 38.0, 42.0),
            WaterTheme::MidnightIndigo => (24.0, 31.0, 45.0),
            WaterTheme::BambooLagoon => (24.0, 38.0, 32.0),
            WaterTheme::Inkstone => (38.0, 35.0, 33.0),
        };
        Rgba {
            r: r / 255.0,
            g: g / 255.0,
            b: b / 255.0,
            a: 0.92,
        }
    }

    /// Receding mid-tier glass for nested Pavilion Queue Floor #2.
    pub fn glass_tier2() -> Rgba {
        let (r, g, b) = match Self::water_theme() {
            WaterTheme::MoonlitJade => (22.0, 35.0, 39.0),
            WaterTheme::MidnightIndigo => (22.0, 28.0, 41.0),
            WaterTheme::BambooLagoon => (22.0, 35.0, 29.0),
            WaterTheme::Inkstone => (35.0, 32.0, 30.0),
        };
        Rgba {
            r: r / 255.0,
            g: g / 255.0,
            b: b / 255.0,
            a: 0.85,
        }
    }

    /// Distant mist-attenuated glass for nested Pavilion Queue Floor #3.
    pub fn glass_tier3() -> Rgba {
        let (r, g, b) = match Self::water_theme() {
            WaterTheme::MoonlitJade => (20.0, 31.0, 35.0),
            WaterTheme::MidnightIndigo => (19.0, 25.0, 37.0),
            WaterTheme::BambooLagoon => (19.0, 31.0, 26.0),
            WaterTheme::Inkstone => (31.0, 29.0, 27.0),
        };
        Rgba {
            r: r / 255.0,
            g: g / 255.0,
            b: b / 255.0,
            a: 0.74,
        }
    }

    pub fn hover() -> Rgba {
        Self::pick(0x2a3f45, 0x2a354a, 0x2a3d35, 0x3e3935)
    }

    pub fn selected() -> Rgba {
        Self::pick(0x273b40, 0x273247, 0x273931, 0x3b3632)
    }

    pub fn border() -> Rgba {
        Self::pick(0x31494f, 0x313e56, 0x31473c, 0x46403a)
    }

    pub fn border_soft() -> Rgba {
        Self::pick(0x26393e, 0x263144, 0x26382f, 0x3a3531)
    }

    pub fn border_strong() -> Rgba {
        Self::pick(0x416068, 0x415170, 0x415e50, 0x575049)
    }

    pub fn text() -> Rgba {
        Self::pick(0xeae2cf, 0xe6e1d6, 0xe9e0cb, 0xebdbb2)
    }

    pub fn muted() -> Rgba {
        Self::pick(0xb4c2bc, 0xb2bac9, 0xb4c1b3, 0xbdae93)
    }

    pub fn dim() -> Rgba {
        Self::pick(0x7c9394, 0x7d8aa4, 0x7e9183, 0x84786c)
    }

    pub fn send_bg() -> Rgba {
        Self::text()
    }

    pub fn send_fg() -> Rgba {
        Self::bg()
    }

    // Metal · Celadon / Moonlight Accent
    pub fn accent() -> Rgba {
        Self::pick(0x82c4ba, 0x83b0e0, 0x84bfa8, 0x7daea3)
    }

    pub fn accent_bg() -> Rgba {
        Self::pick(0x1d3538, 0x1e2c42, 0x1e342d, 0x2c3634)
    }

    // Fire · Cinnabar Vermilion (Needs You)
    pub fn blocked() -> Rgba {
        Self::pick(0xee6e66, 0xf06f68, 0xec6d64, 0xea6962)
    }

    pub fn blocked_bg() -> Rgba {
        Self::pick(0x362225, 0x362028, 0x362322, 0x3a2826)
    }

    // Earth · Imperial Ochre Gold (Ready)
    pub fn ready() -> Rgba {
        Self::pick(0xe2b25c, 0xe5b562, 0xdfb05b, 0xd8a657)
    }

    pub fn ready_bg() -> Rgba {
        Self::pick(0x312d22, 0x312b24, 0x312e21, 0x373023)
    }

    // Wood · Bamboo Jade (Working / Approve)
    pub fn working() -> Rgba {
        Self::pick(0x8ec88c, 0x88c498, 0x93cb86, 0x8ec07c)
    }

    pub fn working_bg() -> Rgba {
        Self::pick(0x1f352a, 0x1d312d, 0x203527, 0x2a3529)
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

    pub fn state_seal(state: AgentState) -> &'static str {
        match state {
            AgentState::Blocked | AgentState::Error => "警",
            AgentState::DoneUnread => "成",
            AgentState::Working => "行",
            AgentState::DoneRead | AgentState::Idle | AgentState::Shell | AgentState::Finished => {
                "静"
            }
        }
    }

    pub fn context_fg(kind: ContextKind) -> Rgba {
        match kind {
            ContextKind::Permission
            | ContextKind::Question
            | ContextKind::Auth
            | ContextKind::Error => Self::blocked(),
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
