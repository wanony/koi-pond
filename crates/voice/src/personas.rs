use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tracing::{debug, warn};

/// Semantic role of a spoken update — used by Xiyouji Cast Mode to assign character voices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechRole {
    /// Manual readback or general announcement (uses active persona).
    Default,
    /// Agent is blocked / needs approval (Sun Wukong speaks in Cast Mode).
    Blocked,
    /// Agent completed a turn and awaits review (Zhu Bajie speaks in Cast Mode).
    Ready,
    /// Whole-pond health briefing (Tang Sanzang speaks in Cast Mode).
    Briefing,
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_speed() -> f32 {
    1.0
}

fn default_local_model() -> String {
    "mlx-community/Kokoro-82M-bf16".to_string()
}

/// One configurable voice persona usable across local (`mlx-audio`, Kokoro, Chatterbox)
/// and cloud (`OpenAI gpt-4o-mini-tts`, `Gemini 2.5 Flash TTS`, `Cartesia Sonic`, `ElevenLabs`) engines.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoicePersona {
    pub id: String,
    pub name: String,
    pub seal: String,
    pub tagline: String,
    /// `"auto"` | `"local"` | `"openai"` | `"gemini"` | `"cartesia"` | `"elevenlabs"` | `"os"`
    #[serde(default = "default_auto")]
    pub provider: String,
    /// Local OpenAI-compatible TTS voice (e.g. Kokoro `"af_heart"`, `"am_fenrir"`, `"bm_george"`,
    /// or blended `"0.6*am_fenrir+0.4*bm_george"`).
    #[serde(default)]
    pub local_voice: String,
    /// Optional per-persona local model override (e.g. `"mlx-community/Qwen3-TTS-12Hz-0.6B-Base-6bit"`
    /// for zero-shot cloning or `"mlx-community/Kokoro-82M-bf16"` for instant speech).
    #[serde(default)]
    pub local_model: Option<String>,
    /// Optional 5–15s reference `.wav` clip (absolute path or filename inside `<config_dir>/voices/`)
    /// for local zero-shot voice cloning (e.g. `"wukong.wav"`).
    #[serde(default)]
    pub ref_audio: Option<String>,
    /// Optional transcript of `ref_audio` to sharpen zero-shot cloning fidelity.
    #[serde(default)]
    pub ref_text: Option<String>,
    /// OpenAI `gpt-4o-mini-tts` voice (`marin`, `cedar`, `ash`, `sage`, `coral`, `ballad`, `verse`).
    #[serde(default)]
    pub openai_voice: String,
    /// Gemini 2.5 Flash TTS voice (`Aoede`, `Fenrir`, `Charon`, `Puck`, `Kore`, `Zephyr`).
    #[serde(default)]
    pub gemini_voice: String,
    /// Optional Cartesia Sonic voice UUID.
    #[serde(default)]
    pub cartesia_voice_id: Option<String>,
    /// Optional ElevenLabs voice ID (supports any custom/community Voice Library ID).
    #[serde(default)]
    pub elevenlabs_voice_id: Option<String>,
    /// Natural-language style & delivery instructions (used by OpenAI `gpt-4o-mini-tts`,
    /// Gemini 2.5 TTS, and local Qwen3-TTS VoiceDesign).
    #[serde(default)]
    pub instructions: String,
    /// Preferred OS fallback voice hint (e.g. `"Zoe"`, `"Evan"`, `"Daniel"`).
    #[serde(default)]
    pub os_voice: Option<String>,
    /// Playback speed multiplier (`0.75` .. `1.35`).
    #[serde(default = "default_speed")]
    pub speed: f32,
    /// Short line spoken when previewing this persona in-app.
    #[serde(default)]
    pub sample_line: String,
}

impl VoicePersona {
    /// Resolves `ref_audio` against `<config_dir>/voices/` and returns it only if the file exists.
    pub fn resolved_ref_audio(&self) -> Option<PathBuf> {
        let raw = self.ref_audio.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        let path = PathBuf::from(raw);
        let candidate = if path.is_absolute() {
            path
        } else {
            voices_clips_dir().join(path)
        };
        if candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    }

    pub fn preview_text(&self) -> String {
        if !self.sample_line.trim().is_empty() {
            return self.sample_line.clone();
        }
        format!("{} voice is ready by the pond.", self.name)
    }
}

/// Persistent user voice configuration stored in `<config_dir>/voices.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceConfig {
    pub active_persona: String,
    #[serde(default)]
    pub cast_mode: bool,
    #[serde(default)]
    pub local_tts_url: Option<String>,
    #[serde(default = "default_local_model")]
    pub local_tts_model: String,
    #[serde(default)]
    pub personas: Vec<VoicePersona>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            active_persona: "sanctuary".into(),
            cast_mode: false,
            local_tts_url: None,
            local_tts_model: default_local_model(),
            personas: default_personas(),
        }
    }
}

impl VoiceConfig {
    pub fn load_or_init() -> Self {
        let path = voices_config_path();
        if path.is_file() {
            match std::fs::read_to_string(&path) {
                Ok(raw) => match serde_json::from_str::<VoiceConfig>(&raw) {
                    Ok(mut cfg) => {
                        if cfg.personas.is_empty() {
                            cfg.personas = default_personas();
                        }
                        if !cfg.personas.iter().any(|p| p.id == cfg.active_persona)
                            && let Some(first) = cfg.personas.first()
                        {
                            cfg.active_persona = first.id.clone();
                        }
                        debug!(path = %path.display(), count = cfg.personas.len(), "loaded voices.json");
                        return cfg;
                    }
                    Err(err) => {
                        warn!(path = %path.display(), "failed to parse voices.json, using defaults: {err}");
                    }
                },
                Err(err) => {
                    warn!(path = %path.display(), "failed to read voices.json: {err}");
                }
            }
        }

        let cfg = Self::default();
        cfg.save_best_effort();
        cfg
    }

    pub fn save_best_effort(&self) {
        let clips_dir = voices_clips_dir();
        if let Err(err) = std::fs::create_dir_all(&clips_dir) {
            debug!(dir = %clips_dir.display(), "could not create voices clips dir: {err}");
        }
        let path = voices_config_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(pretty) = serde_json::to_string_pretty(self) {
            if let Err(err) = std::fs::write(&path, pretty) {
                debug!(path = %path.display(), "could not save voices.json: {err}");
            }
        }
    }

    pub fn active(&self) -> VoicePersona {
        self.personas
            .iter()
            .find(|p| p.id == self.active_persona)
            .cloned()
            .or_else(|| self.personas.first().cloned())
            .unwrap_or_else(|| default_personas().remove(0))
    }

    pub fn by_id(&self, id: &str) -> Option<VoicePersona> {
        self.personas.iter().find(|p| p.id == id).cloned()
    }

    /// Resolves which persona should speak for a given `SpeechRole` (honoring Xiyouji Cast Mode).
    pub fn persona_for_role(&self, role: SpeechRole) -> VoicePersona {
        if self.cast_mode {
            let target_id = match role {
                SpeechRole::Blocked => Some("wukong"),
                SpeechRole::Ready => Some("bajie"),
                SpeechRole::Briefing => Some("sanzang"),
                SpeechRole::Default => None,
            };
            if let Some(id) = target_id
                && let Some(p) = self.by_id(id)
            {
                return p;
            }
        }
        self.active()
    }

    pub fn select_persona(&mut self, id: &str) -> Option<VoicePersona> {
        if let Some(p) = self.by_id(id) {
            self.active_persona = p.id.clone();
            self.cast_mode = false;
            self.save_best_effort();
            Some(p)
        } else {
            None
        }
    }

    /// Cycles through every persona in order, then activates Xiyouji Cast Mode at the end of the loop.
    pub fn cycle_mode(&mut self) -> (String, VoicePersona, bool) {
        if self.cast_mode {
            self.cast_mode = false;
            if let Some(first) = self.personas.first() {
                self.active_persona = first.id.clone();
            }
            self.save_best_effort();
            let p = self.active();
            return (p.name.clone(), p, false);
        }

        let cur_idx = self
            .personas
            .iter()
            .position(|p| p.id == self.active_persona)
            .unwrap_or(0);
        if cur_idx + 1 < self.personas.len() {
            self.active_persona = self.personas[cur_idx + 1].id.clone();
            self.save_best_effort();
            let p = self.active();
            (p.name.clone(), p, false)
        } else {
            self.cast_mode = true;
            self.save_best_effort();
            let preview = self.by_id("wukong").unwrap_or_else(|| self.active());
            ("Xiyouji Cast".to_string(), preview, true)
        }
    }

    pub fn toggle_cast_mode(&mut self) -> bool {
        self.cast_mode = !self.cast_mode;
        self.save_best_effort();
        self.cast_mode
    }
}

pub fn shoal_config_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("SHOAL_CONFIG_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = std::env::var("APPDATA") {
            return PathBuf::from(appdata).join("shoal");
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            return PathBuf::from(profile).join(".config").join("shoal");
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("shoal");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".config").join("shoal");
        }
    }
    PathBuf::from(".shoal")
}

pub fn voices_config_path() -> PathBuf {
    shoal_config_dir().join("voices.json")
}

pub fn voices_clips_dir() -> PathBuf {
    shoal_config_dir().join("voices")
}

pub fn default_personas() -> Vec<VoicePersona> {
    vec![
        VoicePersona {
            id: "sanctuary".into(),
            name: "Sanctuary".into(),
            seal: "音".into(),
            tagline: "Warm, unhurried ChatGPT-call colleague".into(),
            provider: "auto".into(),
            local_voice: "af_heart".into(),
            local_model: None,
            ref_audio: None,
            ref_text: None,
            openai_voice: "marin".into(),
            gemini_voice: "Aoede".into(),
            cartesia_voice_id: Some("a0e99841-438c-4a64-b679-ae501e7d6091".into()),
            elevenlabs_voice_id: Some("21m00Tcm4TlvDq8ikWAM".into()),
            instructions: "Speak in a warm, calm, unhurried conversational tone like a thoughtful colleague on a voice call giving a brief friendly update. Natural phrasing, soft pauses, never robotic.".into(),
            os_voice: Some("Zoe".into()),
            speed: 1.0,
            sample_line: "Sanctuary voice is ready. I will keep your pond updates calm and clear.".into(),
        },
        VoicePersona {
            id: "wukong".into(),
            name: "Sun Wukong".into(),
            seal: "悟".into(),
            tagline: "Bold, playful, charismatic Monkey King (drop wukong.wav to clone)".into(),
            provider: "auto".into(),
            local_voice: "am_fenrir".into(),
            local_model: None,
            ref_audio: Some("wukong.wav".into()),
            ref_text: None,
            openai_voice: "ash".into(),
            gemini_voice: "Fenrir".into(),
            cartesia_voice_id: None,
            elevenlabs_voice_id: Some("TxGEqnHWrfWFTfGW9XjX".into()),
            instructions: "Speak like Sun Wukong the Monkey King: bold, playful, charismatic, slightly raspy mythic hero energy, crisp lively cadence like a confident teammate jumping in to help.".into(),
            os_voice: Some("Evan".into()),
            speed: 1.07,
            sample_line: "Haha, the Great Sage is watching your pond. One flick of my cloud and any stuck koi gets my full attention!".into(),
        },
        VoicePersona {
            id: "sanzang".into(),
            name: "Tang Sanzang".into(),
            seal: "禅".into(),
            tagline: "Serene, measured courtyard Zen sage".into(),
            provider: "auto".into(),
            local_voice: "bm_george".into(),
            local_model: None,
            ref_audio: Some("sanzang.wav".into()),
            ref_text: None,
            openai_voice: "sage".into(),
            gemini_voice: "Charon".into(),
            cartesia_voice_id: None,
            elevenlabs_voice_id: Some("onwK4e9ZLuTAKqWW03F9".into()),
            instructions: "Speak with serene, meditative calm and gentle clarity, unhurried pacing like a wise monk overlooking a quiet garden pond.".into(),
            os_voice: Some("Daniel".into()),
            speed: 0.94,
            sample_line: "Peace to the courtyard. Every agent is steady, and the water remains clear.".into(),
        },
        VoicePersona {
            id: "bajie".into(),
            name: "Zhu Bajie".into(),
            seal: "戒".into(),
            tagline: "Upbeat, warm, jovial sidekick for finished turns".into(),
            provider: "auto".into(),
            local_voice: "am_michael".into(),
            local_model: None,
            ref_audio: Some("bajie.wav".into()),
            ref_text: None,
            openai_voice: "cedar".into(),
            gemini_voice: "Puck".into(),
            cartesia_voice_id: None,
            elevenlabs_voice_id: Some("pNInz6obpgDQGcFmaJgB".into()),
            instructions: "Speak with upbeat, warm, lighthearted buddy energy — cheerful and relaxed, like a friendly companion leaning over to share good news.".into(),
            os_voice: Some("Alex".into()),
            speed: 1.04,
            sample_line: "Hey, good news from the lotus raft! Another turn just wrapped up and is ready for a look.".into(),
        },
        VoicePersona {
            id: "studio_uk".into(),
            name: "British Studio".into(),
            seal: "英".into(),
            tagline: "Crisp, articulate warm UK conversational voice".into(),
            provider: "auto".into(),
            local_voice: "bf_emma".into(),
            local_model: None,
            ref_audio: None,
            ref_text: None,
            openai_voice: "coral".into(),
            gemini_voice: "Kore".into(),
            cartesia_voice_id: None,
            elevenlabs_voice_id: Some("Xb7hH8MSUJpSbSDYk0k2".into()),
            instructions: "Speak with a crisp, warm, natural British conversational accent — calm, articulate, and concise.".into(),
            os_voice: Some("Serena".into()),
            speed: 1.02,
            sample_line: "All quiet across the pond. Ready whenever you want a quick briefing.".into(),
        },
        VoicePersona {
            id: "velvet".into(),
            name: "Velvet Dusk".into(),
            seal: "暮".into(),
            tagline: "Soft, relaxed late-night voice".into(),
            provider: "auto".into(),
            local_voice: "af_bella".into(),
            local_model: None,
            ref_audio: None,
            ref_text: None,
            openai_voice: "ballad".into(),
            gemini_voice: "Zephyr".into(),
            cartesia_voice_id: None,
            elevenlabs_voice_id: Some("EXAVITQu4vr4xnSDxMaL".into()),
            instructions: "Speak in a soft, velvety, low-key evening tone — relaxed, conversational, gentle and unobtrusive.".into(),
            os_voice: Some("Ava".into()),
            speed: 0.97,
            sample_line: "Rain on the pond, agents humming along. I will only speak up when something matters.".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cast_mode_routes_roles_to_xiyouji_personas() {
        let mut cfg = VoiceConfig::default();
        assert_eq!(cfg.persona_for_role(SpeechRole::Blocked).id, "sanctuary");

        cfg.cast_mode = true;
        assert_eq!(cfg.persona_for_role(SpeechRole::Blocked).id, "wukong");
        assert_eq!(cfg.persona_for_role(SpeechRole::Ready).id, "bajie");
        assert_eq!(cfg.persona_for_role(SpeechRole::Briefing).id, "sanzang");
        assert_eq!(cfg.persona_for_role(SpeechRole::Default).id, "sanctuary");
    }

    #[test]
    fn cycle_mode_visits_all_personas_and_cast_mode() {
        let mut cfg = VoiceConfig::default();
        let n = cfg.personas.len();
        for _ in 1..n {
            let (_, _, is_cast) = cfg.cycle_mode();
            assert!(!is_cast);
        }
        let (_, _, is_cast) = cfg.cycle_mode();
        assert!(is_cast);
        let (_, p, is_cast_again) = cfg.cycle_mode();
        assert!(!is_cast_again);
        assert_eq!(p.id, "sanctuary");
    }
}
