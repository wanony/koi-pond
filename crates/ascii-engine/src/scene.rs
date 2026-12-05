use crate::grid::{AsciiGrid, ColorRgb, HitTarget};
use herdr_client::AgentState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneKind {
    Koi,
    Reef,
    Deck,
}

impl SceneKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Koi => "Koi Pond",
            Self::Reef => "Reef",
            Self::Deck => "Deck",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Koi => Self::Reef,
            Self::Reef => Self::Deck,
            Self::Deck => Self::Koi,
        }
    }
}

/// Controls which Journey to the West pixel characters accompany the koi pond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastPreset {
    All5,
    WukongAndBajie,
    PadsOnly,
}

impl CastPreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::All5 => "All 5 Cast",
            Self::WukongAndBajie => "Wukong & Bajie",
            Self::PadsOnly => "Lily Pads Only",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::All5 => Self::WukongAndBajie,
            Self::WukongAndBajie => Self::PadsOnly,
            Self::PadsOnly => Self::All5,
        }
    }
}

/// Controls ambient rain falling onto the koi pond and reacting with ASCII ripples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeatherMode {
    Drizzle,
    Shower,
    Clear,
}

impl WeatherMode {
    pub fn next(self) -> Self {
        match self {
            Self::Drizzle => Self::Shower,
            Self::Shower => Self::Clear,
            Self::Clear => Self::Drizzle,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Drizzle => "Gentle Rain",
            Self::Shower => "Courtyard Rain",
            Self::Clear => "Clear Night",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Drizzle => "Drizzle",
            Self::Shower => "Rain",
            Self::Clear => "Clear",
        }
    }

    pub fn seal(self) -> &'static str {
        match self {
            Self::Drizzle => "雨",
            Self::Shower => "霖",
            Self::Clear => "月",
        }
    }
}

/// Interactive Journey to the West companions & lily pad clusters linked to live shoal telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionKind {
    /// Escorts blocked/needs-you koi; click to jump to next needing-you (or working) agent.
    Wukong,
    /// Naps when serene, perks up when finished turns are ready; click to jump to next ready agent.
    Bajie,
    /// Reflects herdr-core & overall shoal serenity alongside the lantern; click for shoal briefing.
    Sanzang,
    /// Guards live git changes/churn; click to jump straight to Changes/Diff.
    Wujing,
    /// Reflects active branches/worktrees & PR stream; click to open PRs/Worktrees & refresh repo.
    Horse,
    /// NW lily pad sanctuary linked to actively working koi; click to focus next working agent.
    LilyPadWork,
    /// SE lily pad sanctuary linked to ready/completed koi; click to focus next ready/done agent.
    LilyPadReady,
}

/// Real-time workspace telemetry fed into `KoiScene` so lily pads, water currents, and companions
/// reflect genuine agent & repository state.
#[derive(Debug, Clone, Copy, Default)]
pub struct PondMetrics {
    pub connected: bool,
    pub dirty_files: usize,
    pub total_churn: usize,
    pub worktree_count: usize,
    pub branch_count: usize,
    pub subagent_count: usize,
    pub needs_you_count: usize,
    pub ready_count: usize,
    pub working_count: usize,
    pub done_count: usize,
    pub idle_count: usize,
}

/// Embedded crisp 32-bit pixel-art sprites composited smoothly over the ASCII koi pond.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpriteKind {
    PadLotus,
    PadDew,
    Lantern,
    Bajie,
    Wukong,
    Sanzang,
    Wujing,
    Horse,
    Petals,
}

/// One pixel-art sprite placement emitted by a scene for GPU painting in `AsciiStageView`.
#[derive(Debug, Clone)]
pub struct SpriteDraw {
    pub kind: SpriteKind,
    /// Center position in grid cell coordinates.
    pub col: f32,
    pub row: f32,
    /// Target logical pixel width (height computed from original sprite aspect ratio).
    pub width_px: f32,
    pub flip_x: bool,
    pub shadow: bool,
    pub shadow_dy_frac: f32,
    /// Optional warm ambient halo painted behind the sprite (`color`, `radius_px`, `alpha`).
    pub glow: Option<(ColorRgb, f32, f32)>,
}

/// Lightweight agent snapshot handed to ASCII scenes whenever workspace state changes.
#[derive(Debug, Clone)]
pub struct SceneAgent {
    pub address: String,
    pub label: String,
    pub project: String,
    pub app: String,
    pub state: AgentState,
    pub parent: Option<String>,
    pub headline: Option<String>,
    pub selected: bool,
    pub pinned: bool,
}

/// Floating UI whisper pill rendered smoothly over non-idle / selected koi.
#[derive(Debug, Clone)]
pub struct FloatingLabel {
    pub col: f32,
    pub row: f32,
    pub text: String,
    pub dot_color: ColorRgb,
    pub selected: bool,
}

/// Curated dark water sanctuary themes (all dark-only so koi and pixel sprites glow cleanly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WaterTheme {
    MoonlitJade = 0,
    MidnightIndigo = 1,
    BambooLagoon = 2,
    Inkstone = 3,
}

impl WaterTheme {
    pub fn from_u8(v: u8) -> Self {
        match v % 4 {
            0 => Self::MoonlitJade,
            1 => Self::MidnightIndigo,
            2 => Self::BambooLagoon,
            _ => Self::Inkstone,
        }
    }

    pub fn next(self) -> Self {
        Self::from_u8((self as u8) + 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MoonlitJade => "Moonlit Jade",
            Self::MidnightIndigo => "Midnight Indigo",
            Self::BambooLagoon => "Bamboo Lagoon",
            Self::Inkstone => "Inkstone",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::MoonlitJade => "Jade",
            Self::MidnightIndigo => "Indigo",
            Self::BambooLagoon => "Lagoon",
            Self::Inkstone => "Inkstone",
        }
    }

    pub fn seal(self) -> &'static str {
        match self {
            Self::MoonlitJade => "碧",
            Self::MidnightIndigo => "夜",
            Self::BambooLagoon => "竹",
            Self::Inkstone => "墨",
        }
    }

    pub fn scene_palette(self) -> ScenePalette {
        match self {
            Self::MoonlitJade => ScenePalette::moonlit_jade(),
            Self::MidnightIndigo => ScenePalette::midnight_indigo(),
            Self::BambooLagoon => ScenePalette::bamboo_lagoon(),
            Self::Inkstone => ScenePalette::gruvbox_dark(),
        }
    }
}

/// Tranquil Dark Water × Chinese Wu Xing natural pigment palette.
#[derive(Debug, Clone, Copy)]
pub struct ScenePalette {
    pub bg: ColorRgb,
    pub water_deep: ColorRgb,
    pub water_glow: ColorRgb,
    pub water_tint: ColorRgb,
    pub caustic: ColorRgb,
    pub shadow: ColorRgb,
    pub fg: ColorRgb,
    pub dim: ColorRgb,
    pub pill_bg: ColorRgb,
    pub accent: ColorRgb,       // Metal · Celadon
    pub working: ColorRgb,      // Wood · Bamboo Jade
    pub blocked: ColorRgb,      // Fire · Cinnabar Vermilion
    pub error: ColorRgb,
    pub ready: ColorRgb,        // Earth · Imperial Ochre Gold
    pub idle: ColorRgb,
    pub selected_ring: ColorRgb,
    pub koi_pearl: ColorRgb,
    pub koi_ink: ColorRgb,
    pub eye_color: ColorRgb,
    pub pad: ColorRgb,
    pub lotus: ColorRgb,
}

impl ScenePalette {
    /// Moonlit Jade Pond (月影碧池) — tranquil deep teal-jade courtyard water.
    pub fn moonlit_jade() -> Self {
        Self {
            bg: ColorRgb::from_hex(0x162225),
            water_deep: ColorRgb::from_hex(0x0f181b),
            water_glow: ColorRgb::from_hex(0x1f3337),
            water_tint: ColorRgb::from_hex(0x325257),
            caustic: ColorRgb::from_hex(0x233b3f),
            shadow: ColorRgb::from_hex(0x0a1113),
            fg: ColorRgb::from_hex(0xeae2cf),
            dim: ColorRgb::from_hex(0x7c9394),
            pill_bg: ColorRgb::from_hex(0x1b292d),
            accent: ColorRgb::from_hex(0x82c4ba),
            working: ColorRgb::from_hex(0x8ec88c),
            blocked: ColorRgb::from_hex(0xee6e66),
            error: ColorRgb::from_hex(0xee6e66),
            ready: ColorRgb::from_hex(0xe2b25c),
            idle: ColorRgb::from_hex(0x647d80),
            selected_ring: ColorRgb::from_hex(0xe2b25c),
            koi_pearl: ColorRgb::from_hex(0xf4ead0),
            koi_ink: ColorRgb::from_hex(0x293b3f),
            eye_color: ColorRgb::from_hex(0xfffdf2),
            pad: ColorRgb::from_hex(0x567d62),
            lotus: ColorRgb::from_hex(0xe096aa),
        }
    }

    /// Midnight Indigo Courtyard (夜岚幽潭) — velvet night-sky reflection pond.
    pub fn midnight_indigo() -> Self {
        Self {
            bg: ColorRgb::from_hex(0x151b27),
            water_deep: ColorRgb::from_hex(0x0e131d),
            water_glow: ColorRgb::from_hex(0x1e283b),
            water_tint: ColorRgb::from_hex(0x314361),
            caustic: ColorRgb::from_hex(0x223047),
            shadow: ColorRgb::from_hex(0x090d14),
            fg: ColorRgb::from_hex(0xe6e1d6),
            dim: ColorRgb::from_hex(0x7d8aa4),
            pill_bg: ColorRgb::from_hex(0x1b2231),
            accent: ColorRgb::from_hex(0x83b0e0),
            working: ColorRgb::from_hex(0x88c498),
            blocked: ColorRgb::from_hex(0xf06f68),
            error: ColorRgb::from_hex(0xf06f68),
            ready: ColorRgb::from_hex(0xe5b562),
            idle: ColorRgb::from_hex(0x61708a),
            selected_ring: ColorRgb::from_hex(0xe5b562),
            koi_pearl: ColorRgb::from_hex(0xf5edd9),
            koi_ink: ColorRgb::from_hex(0x2b3446),
            eye_color: ColorRgb::from_hex(0xfffdf5),
            pad: ColorRgb::from_hex(0x4f7563),
            lotus: ColorRgb::from_hex(0xe399b0),
        }
    }

    /// Suzhou Bamboo Lagoon (竹影青沼) — shaded deep moss-emerald scholar garden pond.
    pub fn bamboo_lagoon() -> Self {
        Self {
            bg: ColorRgb::from_hex(0x16211c),
            water_deep: ColorRgb::from_hex(0x0f1713),
            water_glow: ColorRgb::from_hex(0x1f3028),
            water_tint: ColorRgb::from_hex(0x314d3f),
            caustic: ColorRgb::from_hex(0x22372d),
            shadow: ColorRgb::from_hex(0x0a100d),
            fg: ColorRgb::from_hex(0xe9e0cb),
            dim: ColorRgb::from_hex(0x7e9183),
            pill_bg: ColorRgb::from_hex(0x1c2923),
            accent: ColorRgb::from_hex(0x84bfa8),
            working: ColorRgb::from_hex(0x93cb86),
            blocked: ColorRgb::from_hex(0xec6d64),
            error: ColorRgb::from_hex(0xec6d64),
            ready: ColorRgb::from_hex(0xdfb05b),
            idle: ColorRgb::from_hex(0x64786b),
            selected_ring: ColorRgb::from_hex(0xdfb05b),
            koi_pearl: ColorRgb::from_hex(0xf3e8cb),
            koi_ink: ColorRgb::from_hex(0x2c3a33),
            eye_color: ColorRgb::from_hex(0xfffdf0),
            pad: ColorRgb::from_hex(0x577e5b),
            lotus: ColorRgb::from_hex(0xdf95a8),
        }
    }

    /// Deep Gruvbox Soft Dark ("Inkstone" 松烟墨池) with Wu Xing natural pigments.
    pub fn gruvbox_dark() -> Self {
        Self {
            bg: ColorRgb::from_hex(0x262422),
            water_deep: ColorRgb::from_hex(0x1d1b1a),
            water_glow: ColorRgb::from_hex(0x2d2b28),
            water_tint: ColorRgb::from_hex(0x3d433e),
            caustic: ColorRgb::from_hex(0x312f2c),
            shadow: ColorRgb::from_hex(0x141211),
            fg: ColorRgb::from_hex(0xebdbb2),
            dim: ColorRgb::from_hex(0x84786c),
            pill_bg: ColorRgb::from_hex(0x2d2a28),
            accent: ColorRgb::from_hex(0x7daea3),
            working: ColorRgb::from_hex(0x8ec07c),
            blocked: ColorRgb::from_hex(0xea6962),
            error: ColorRgb::from_hex(0xea6962),
            ready: ColorRgb::from_hex(0xd8a657),
            idle: ColorRgb::from_hex(0x7c6f64),
            selected_ring: ColorRgb::from_hex(0xd8a657),
            koi_pearl: ColorRgb::from_hex(0xf2e5bc),
            koi_ink: ColorRgb::from_hex(0x46403a),
            eye_color: ColorRgb::from_hex(0xfffbeb),
            pad: ColorRgb::from_hex(0x567656),
            lotus: ColorRgb::from_hex(0xd892a4),
        }
    }

    pub fn tint_for(&self, state: AgentState) -> ColorRgb {
        match state {
            AgentState::Blocked => self.blocked,
            AgentState::Error => self.error,
            AgentState::Working => self.working,
            AgentState::DoneUnread => self.ready,
            AgentState::DoneRead => self.dim,
            AgentState::Idle | AgentState::Shell | AgentState::Finished => self.idle,
        }
    }
}

impl Default for ScenePalette {
    fn default() -> Self {
        Self::moonlit_jade()
    }
}

pub trait AsciiScene: Send {
    fn set_palette(&mut self, _palette: ScenePalette) {}
    fn set_layout_metrics(&mut self, _is_portrait: bool, _top_safe_rows: f32, _bottom_safe_rows: f32) {}
    fn set_cast_preset(&mut self, _preset: CastPreset) {}
    fn set_weather(&mut self, _weather: WeatherMode) {}
    fn set_voice_level(&mut self, _level: f32) {}
    fn set_metrics(&mut self, _metrics: PondMetrics) {}
    fn trigger_completion(&mut self, _address: &str) {}
    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize);
    fn drop_prompt(&mut self, address: &str, preview: &str);
    fn tap(&mut self, _col: f32, _row: f32) -> Option<CompanionKind> {
        None
    }
    fn step(&mut self, dt: f32, now_sec: f32, cols: usize, rows: usize);
    fn paint(
        &self,
        grid: &mut AsciiGrid,
        hits: &mut Vec<HitTarget>,
        labels: &mut Vec<FloatingLabel>,
        now_sec: f32,
    );
    fn paint_sprites(&self, _sprites: &mut Vec<SpriteDraw>, _now_sec: f32) {}
}

/// Subtle single-glyph status pulse for compact indicators.
pub fn micro_sprite(state: AgentState, frame: usize) -> &'static str {
    match state {
        AgentState::Blocked | AgentState::Error => "●",
        AgentState::Working => match frame % 4 {
            0 => "◐",
            1 => "◓",
            2 => "◑",
            _ => "◒",
        },
        AgentState::DoneUnread => "●",
        AgentState::DoneRead => "○",
        AgentState::Idle => "·",
        AgentState::Shell => "›",
        AgentState::Finished => "·",
    }
}
