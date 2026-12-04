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

/// Lightweight agent snapshot handed to ASCII scenes whenever workspace state changes.
#[derive(Debug, Clone)]
pub struct SceneAgent {
    pub address: String,
    pub label: String,
    pub project: String,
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

/// Gruvbox-Soft × Chinese Wu Xing pigment palette (supports both Soft Dark & Soft Light).
#[derive(Debug, Clone, Copy)]
pub struct ScenePalette {
    pub is_light: bool,
    pub bg: ColorRgb,
    pub water_tint: ColorRgb,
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
    /// Gruvbox Soft Dark ("Inkstone") with Wu Xing natural pigments.
    pub fn gruvbox_dark() -> Self {
        Self {
            is_light: false,
            bg: ColorRgb::from_hex(0x282624),
            water_tint: ColorRgb::from_hex(0x3a3f3b),
            shadow: ColorRgb::from_hex(0x161413),
            fg: ColorRgb::from_hex(0xebdbb2),
            dim: ColorRgb::from_hex(0x84786c),
            pill_bg: ColorRgb::from_hex(0x2e2b29),
            accent: ColorRgb::from_hex(0x7daea3),
            working: ColorRgb::from_hex(0x8ec07c),
            blocked: ColorRgb::from_hex(0xea6962),
            error: ColorRgb::from_hex(0xea6962),
            ready: ColorRgb::from_hex(0xd8a657),
            idle: ColorRgb::from_hex(0x7c6f64),
            selected_ring: ColorRgb::from_hex(0x7daea3),
            koi_pearl: ColorRgb::from_hex(0xf2e5bc),
            koi_ink: ColorRgb::from_hex(0x46403a),
            eye_color: ColorRgb::from_hex(0xfffbeb),
            pad: ColorRgb::from_hex(0x567656),
            lotus: ColorRgb::from_hex(0xd892a4),
        }
    }

    /// Gruvbox Soft Light ("Xuan Paper") with Wu Xing natural pigments.
    pub fn gruvbox_light() -> Self {
        Self {
            is_light: true,
            bg: ColorRgb::from_hex(0xf2e8cf),
            water_tint: ColorRgb::from_hex(0xd2d9ca),
            shadow: ColorRgb::from_hex(0xccc0a6),
            fg: ColorRgb::from_hex(0x3c3836),
            dim: ColorRgb::from_hex(0x8f8173),
            pill_bg: ColorRgb::from_hex(0xf5edd9),
            accent: ColorRgb::from_hex(0x457b7a),
            working: ColorRgb::from_hex(0x427b58),
            blocked: ColorRgb::from_hex(0xbc3f2f),
            error: ColorRgb::from_hex(0xbc3f2f),
            ready: ColorRgb::from_hex(0xb57614),
            idle: ColorRgb::from_hex(0x8f8173),
            selected_ring: ColorRgb::from_hex(0x457b7a),
            koi_pearl: ColorRgb::from_hex(0xfcf6e4),
            koi_ink: ColorRgb::from_hex(0x504945),
            eye_color: ColorRgb::from_hex(0x2d2824),
            pad: ColorRgb::from_hex(0x688964),
            lotus: ColorRgb::from_hex(0xb86280),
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
        Self::gruvbox_dark()
    }
}

pub trait AsciiScene: Send {
    fn set_palette(&mut self, _palette: ScenePalette) {}
    fn sync(&mut self, agents: &[SceneAgent], cols: usize, rows: usize);
    fn drop_prompt(&mut self, address: &str, preview: &str);
    fn tap(&mut self, _col: f32, _row: f32) {}
    fn step(&mut self, dt: f32, now_sec: f32, cols: usize, rows: usize);
    fn paint(
        &self,
        grid: &mut AsciiGrid,
        hits: &mut Vec<HitTarget>,
        labels: &mut Vec<FloatingLabel>,
        now_sec: f32,
    );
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
