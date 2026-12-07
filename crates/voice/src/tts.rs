use crate::audio::{play_pcm_i16_mono, play_water_chime, play_wav_bytes};
use crate::personas::{SpeechRole, VoiceConfig, VoicePersona};
use anyhow::{Result, anyhow};
use base64::Engine as _;
use parking_lot::{Mutex, RwLock};
use serde_json::{Value, json};
use std::collections::BinaryHeap;
use std::net::{SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(target_os = "macos")]
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::Notify;
use tracing::{debug, info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpeechPriority {
    Manual = 1,
    Ready = 2,
    Urgent = 3,
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct SpeechItem {
    priority: SpeechPriority,
    seq: u64,
    role: SpeechRole,
    persona_override: Option<String>,
    text: String,
    chime: bool,
}

impl Ord for SpeechItem {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.priority
            .cmp(&other.priority)
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for SpeechItem {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

enum SynthesizedAudio {
    Wav(Vec<u8>),
    PcmI16 { bytes: Vec<u8>, sample_rate: u32 },
}

#[derive(Debug, Clone)]
enum ResolvedBackend {
    LocalHttp {
        url: String,
        api_key: String,
        default_model: String,
        label: &'static str,
    },
    OpenAi {
        api_key: String,
        model: String,
    },
    ElevenLabs {
        api_key: String,
    },
    Cartesia {
        api_key: String,
    },
    Gemini {
        api_key: String,
        model: String,
    },
    NativeOs,
}

impl ResolvedBackend {
    fn label(&self) -> &'static str {
        match self {
            Self::LocalHttp { label, .. } => label,
            Self::OpenAi { .. } => "openai-tts",
            Self::ElevenLabs { .. } => "elevenlabs",
            Self::Cartesia { .. } => "cartesia",
            Self::Gemini { .. } => "gemini-tts",
            Self::NativeOs => native_fallback_label(),
        }
    }
}

/// Calm, non-overlapping cross-platform TTS speaker queue with Voice Personas & Cast Mode.
///
/// Supports:
/// - Local OpenAI-compatible neural TTS (`mlx-audio` Kokoro / Qwen3-TTS `ref_audio` cloning,
///   `kokoro-fastapi`, `fastkokoro`, `Chatterbox-TTS-Server`) via `SHOAL_TTS_URL`, `voices.json`,
///   or automatic local probe on `127.0.0.1:8000` / `127.0.0.1:8880`
/// - OpenAI `gpt-4o-mini-tts` (`OPENAI_API_KEY`, steerable via persona `instructions` + `marin`/`cedar`/`ash`)
/// - ElevenLabs Flash v2.5 (`ELEVENLABS_API_KEY`, raw 24kHz PCM)
/// - Cartesia Sonic-3 (`CARTESIA_API_KEY`, native WAV)
/// - Gemini 2.5 Flash TTS (`GEMINI_API_KEY`, native 24kHz PCM)
/// - Smart OS fallback (`say` with macOS Premium/Enhanced voice auto-detection, Windows Speech, Linux `spd-say`).
pub struct SpeechSpeaker {
    queue: Arc<Mutex<BinaryHeap<SpeechItem>>>,
    notify: Arc<Notify>,
    muted: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    interrupt: Arc<AtomicBool>,
    seq: Arc<std::sync::atomic::AtomicU64>,
    config: Arc<RwLock<VoiceConfig>>,
    active_provider: Arc<RwLock<&'static str>>,
}

impl SpeechSpeaker {
    pub fn spawn(rt: &tokio::runtime::Handle) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(24))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let voice_cfg = VoiceConfig::load_or_init();
        let initial_backend = resolve_backend(&voice_cfg.active(), &voice_cfg);
        let initial_label = initial_backend.label();
        info!(
            provider = initial_label,
            persona = %voice_cfg.active_persona,
            cast_mode = voice_cfg.cast_mode,
            "Shoal TTS speaker ready"
        );

        let config = Arc::new(RwLock::new(voice_cfg));
        let active_provider = Arc::new(RwLock::new(initial_label));
        let queue: Arc<Mutex<BinaryHeap<SpeechItem>>> = Arc::new(Mutex::new(BinaryHeap::new()));
        let notify = Arc::new(Notify::new());
        let muted = Arc::new(AtomicBool::new(false));
        let speaking = Arc::new(AtomicBool::new(false));
        let interrupt = Arc::new(AtomicBool::new(false));

        let q_w = Arc::clone(&queue);
        let n_w = Arc::clone(&notify);
        let m_w = Arc::clone(&muted);
        let s_w = Arc::clone(&speaking);
        let i_w = Arc::clone(&interrupt);
        let c_w = Arc::clone(&config);
        let p_w = Arc::clone(&active_provider);

        rt.spawn(async move {
            loop {
                let next = { q_w.lock().pop() };
                let Some(item) = next else {
                    n_w.notified().await;
                    continue;
                };
                if m_w.load(Ordering::Relaxed) {
                    continue;
                }
                i_w.store(false, Ordering::Relaxed);
                s_w.store(true, Ordering::Relaxed);

                if item.chime {
                    let int_c = Arc::clone(&i_w);
                    let _ = tokio::task::spawn_blocking(move || play_water_chime(&int_c)).await;
                }

                if !i_w.load(Ordering::Relaxed) && !m_w.load(Ordering::Relaxed) {
                    let (cfg_snapshot, persona) = {
                        let guard = c_w.read();
                        let p = item
                            .persona_override
                            .as_deref()
                            .and_then(|id| guard.by_id(id))
                            .unwrap_or_else(|| guard.persona_for_role(item.role));
                        (guard.clone(), p)
                    };
                    let backend = resolve_backend(&persona, &cfg_snapshot);
                    *p_w.write() = backend.label();
                    debug!(
                        provider = backend.label(),
                        persona = %persona.id,
                        "speaking Shoal update"
                    );

                    match backend {
                        ResolvedBackend::NativeOs => {
                            speak_native_os(&item.text, &persona, &i_w).await;
                        }
                        other => match synthesize_with_backend(&http, &other, &persona, &item.text).await {
                            Ok(audio) => {
                                let int_c = Arc::clone(&i_w);
                                let play_res = tokio::task::spawn_blocking(move || match audio {
                                    SynthesizedAudio::Wav(wav) => play_wav_bytes(&wav, &int_c),
                                    SynthesizedAudio::PcmI16 { bytes, sample_rate } => {
                                        play_pcm_i16_mono(&bytes, sample_rate, &int_c)
                                    }
                                })
                                .await;
                                if let Ok(Err(err)) = play_res {
                                    warn!("cpal audio playback failed, falling back to OS TTS: {err}");
                                    speak_native_os(&item.text, &persona, &i_w).await;
                                }
                            }
                            Err(err) => {
                                warn!(
                                    provider = other.label(),
                                    persona = %persona.id,
                                    "neural TTS failed, falling back to OS TTS: {err}"
                                );
                                speak_native_os(&item.text, &persona, &i_w).await;
                            }
                        },
                    }
                }
                s_w.store(false, Ordering::Relaxed);
            }
        });

        Self {
            queue,
            notify,
            muted,
            speaking,
            interrupt,
            seq: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            config,
            active_provider,
        }
    }

    pub fn provider_label(&self) -> &'static str {
        let cfg = self.config.read();
        let backend = resolve_backend(&cfg.active(), &cfg);
        let label = backend.label();
        *self.active_provider.write() = label;
        label
    }

    pub fn config_snapshot(&self) -> VoiceConfig {
        self.config.read().clone()
    }

    pub fn reload_config(&self) -> VoiceConfig {
        let fresh = VoiceConfig::load_or_init();
        let backend_label = resolve_backend(&fresh.active(), &fresh).label();
        *self.config.write() = fresh.clone();
        *self.active_provider.write() = backend_label;
        fresh
    }

    pub fn cycle_mode(&self) -> (String, VoicePersona, bool) {
        let res = self.config.write().cycle_mode();
        let cfg = self.config.read();
        *self.active_provider.write() = resolve_backend(&res.1, &cfg).label();
        res
    }

    pub fn select_persona(&self, id: &str) -> Option<VoicePersona> {
        let res = self.config.write().select_persona(id);
        if let Some(ref p) = res {
            let cfg = self.config.read();
            *self.active_provider.write() = resolve_backend(p, &cfg).label();
        }
        res
    }

    pub fn toggle_cast_mode(&self) -> (bool, VoicePersona) {
        let mut guard = self.config.write();
        let on = guard.toggle_cast_mode();
        let preview = if on {
            guard.by_id("wukong").unwrap_or_else(|| guard.active())
        } else {
            guard.active()
        };
        let label = resolve_backend(&preview, &guard).label();
        *self.active_provider.write() = label;
        (on, preview)
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        if muted {
            self.interrupt_now();
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    pub fn interrupt_now(&self) {
        self.interrupt.store(true, Ordering::Relaxed);
        self.queue.lock().clear();
    }

    pub fn enqueue(
        &self,
        priority: SpeechPriority,
        role: SpeechRole,
        persona_override: Option<String>,
        text: String,
        chime: bool,
    ) {
        let clean = sanitize_for_speech(&text);
        if clean.is_empty() || self.muted.load(Ordering::Relaxed) {
            return;
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.queue.lock();
        // Keep queue calm and bounded (never backlog stale briefings)
        if guard.len() >= 4 {
            guard.clear();
        }
        guard.push(SpeechItem {
            priority,
            seq,
            role,
            persona_override,
            text: clean,
            chime,
        });
        drop(guard);
        self.notify.notify_one();
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn tcp_port_open(port: u16) -> bool {
    let addr: SocketAddr = ([127, 0, 0, 1], port).into();
    TcpStream::connect_timeout(&addr, Duration::from_millis(75)).is_ok()
}

fn discover_local_tts(cfg: &VoiceConfig) -> Option<ResolvedBackend> {
    if let Some(url) = non_empty_env("SHOAL_TTS_URL") {
        let model = non_empty_env("SHOAL_TTS_MODEL").unwrap_or_else(|| cfg.local_tts_model.clone());
        let label = if url.contains(":8000") || model.to_ascii_lowercase().contains("mlx") {
            "mlx-audio"
        } else {
            "local-tts"
        };
        return Some(ResolvedBackend::LocalHttp {
            url,
            api_key: non_empty_env("SHOAL_TTS_API_KEY").unwrap_or_default(),
            default_model: model,
            label,
        });
    }
    if let Some(url) = cfg
        .local_tts_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label = if url.contains(":8000") || cfg.local_tts_model.to_ascii_lowercase().contains("mlx") {
            "mlx-audio"
        } else {
            "local-tts"
        };
        return Some(ResolvedBackend::LocalHttp {
            url: url.to_string(),
            api_key: non_empty_env("SHOAL_TTS_API_KEY").unwrap_or_default(),
            default_model: cfg.local_tts_model.clone(),
            label,
        });
    }
    // Zero-config auto-discovery of local `mlx-audio` (:8000) or `kokoro-fastapi` / `fastkokoro` (:8880)
    if tcp_port_open(8000) {
        return Some(ResolvedBackend::LocalHttp {
            url: "http://127.0.0.1:8000/v1/audio/speech".into(),
            api_key: String::new(),
            default_model: non_empty_env("SHOAL_TTS_MODEL")
                .unwrap_or_else(|| cfg.local_tts_model.clone()),
            label: "mlx-audio",
        });
    }
    if tcp_port_open(8880) {
        return Some(ResolvedBackend::LocalHttp {
            url: "http://127.0.0.1:8880/v1/audio/speech".into(),
            api_key: String::new(),
            default_model: non_empty_env("SHOAL_TTS_MODEL").unwrap_or_else(|| "kokoro".into()),
            label: "kokoro-http",
        });
    }
    None
}

fn resolve_backend(persona: &VoicePersona, cfg: &VoiceConfig) -> ResolvedBackend {
    let pref = persona.provider.trim().to_ascii_lowercase();

    // 1. Explicit per-persona provider override (lets users mix e.g. local cloned Wukong + cloud OpenAI!)
    match pref.as_str() {
        "local" => {
            if let Some(b) = discover_local_tts(cfg) {
                return b;
            }
        }
        "openai" => {
            if let Some(api_key) = non_empty_env("OPENAI_API_KEY") {
                return ResolvedBackend::OpenAi {
                    api_key,
                    model: non_empty_env("SHOAL_TTS_MODEL")
                        .unwrap_or_else(|| "gpt-4o-mini-tts".into()),
                };
            }
        }
        "elevenlabs" => {
            if let Some(api_key) = non_empty_env("ELEVENLABS_API_KEY") {
                return ResolvedBackend::ElevenLabs { api_key };
            }
        }
        "cartesia" => {
            if let Some(api_key) = non_empty_env("CARTESIA_API_KEY") {
                return ResolvedBackend::Cartesia { api_key };
            }
        }
        "gemini" => {
            if let Some(api_key) = non_empty_env("GEMINI_API_KEY") {
                return ResolvedBackend::Gemini {
                    api_key,
                    model: non_empty_env("SHOAL_GEMINI_TTS_MODEL")
                        .unwrap_or_else(|| "gemini-2.5-flash-preview-tts".into()),
                };
            }
        }
        "os" => return ResolvedBackend::NativeOs,
        _ => {}
    }

    // 2. If persona has an actual existing `ref_audio` clip on disk AND a local server is alive,
    //    prefer the local server so zero-shot voice cloning works immediately!
    if persona.resolved_ref_audio().is_some()
        && let Some(local) = discover_local_tts(cfg)
    {
        return local;
    }

    // 3. Explicit SHOAL_TTS_URL env var always wins next
    if non_empty_env("SHOAL_TTS_URL").is_some()
        && let Some(local) = discover_local_tts(cfg)
    {
        return local;
    }

    // 4. Cloud neural APIs (when configured via environment keys)
    if let Some(api_key) = non_empty_env("OPENAI_API_KEY") {
        return ResolvedBackend::OpenAi {
            api_key,
            model: non_empty_env("SHOAL_TTS_MODEL").unwrap_or_else(|| "gpt-4o-mini-tts".into()),
        };
    }
    if let Some(api_key) = non_empty_env("ELEVENLABS_API_KEY") {
        return ResolvedBackend::ElevenLabs { api_key };
    }
    if let Some(api_key) = non_empty_env("CARTESIA_API_KEY") {
        return ResolvedBackend::Cartesia { api_key };
    }
    if let Some(api_key) = non_empty_env("GEMINI_API_KEY") {
        return ResolvedBackend::Gemini {
            api_key,
            model: non_empty_env("SHOAL_GEMINI_TTS_MODEL")
                .unwrap_or_else(|| "gemini-2.5-flash-preview-tts".into()),
        };
    }

    // 5. Auto-discovered local neural server (`mlx-audio` on :8000 or `kokoro-fastapi` on :8880)
    if let Some(local) = discover_local_tts(cfg) {
        return local;
    }

    // 6. Smart OS fallback
    ResolvedBackend::NativeOs
}

async fn synthesize_with_backend(
    http: &reqwest::Client,
    backend: &ResolvedBackend,
    persona: &VoicePersona,
    text: &str,
) -> Result<SynthesizedAudio> {
    match backend {
        ResolvedBackend::LocalHttp {
            url,
            api_key,
            default_model,
            ..
        } => {
            let model = persona
                .local_model
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(default_model.as_str());
            let voice = non_empty_env("SHOAL_TTS_VOICE").unwrap_or_else(|| {
                if persona.local_voice.is_empty() {
                    "af_heart".to_string()
                } else {
                    persona.local_voice.clone()
                }
            });
            let speed = persona.speed.clamp(0.7, 1.4);
            let lang_code = if voice.starts_with('b') { "b" } else { "a" };

            let mut body = json!({
                "model": model,
                "voice": voice,
                "input": text,
                "response_format": "wav",
                "speed": speed,
                "lang_code": lang_code,
            });
            if let Some(map) = body.as_object_mut() {
                // Attach zero-shot `ref_audio` cloning path if the user placed a clip on disk
                if let Some(ref_path) = persona.resolved_ref_audio() {
                    map.insert(
                        "ref_audio".into(),
                        Value::String(ref_path.to_string_lossy().into_owned()),
                    );
                    if let Some(ref_text) = persona
                        .ref_text
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                    {
                        map.insert("ref_text".into(), Value::String(ref_text.to_string()));
                    }
                }
                // Pass natural-language style instructions to instruct-capable local models (Qwen3-TTS / Chatterbox)
                let model_lower = model.to_ascii_lowercase();
                if !persona.instructions.trim().is_empty()
                    && (model_lower.contains("qwen")
                        || model_lower.contains("chatterbox")
                        || model_lower.contains("instruct")
                        || model_lower.contains("design"))
                {
                    map.insert(
                        "instruct".into(),
                        Value::String(persona.instructions.clone()),
                    );
                }
            }

            let mut req = http.post(url).json(&body);
            if !api_key.is_empty() {
                req = req.bearer_auth(api_key);
            }
            let bytes = req.send().await?.error_for_status()?.bytes().await?;
            Ok(SynthesizedAudio::Wav(bytes.to_vec()))
        }

        ResolvedBackend::OpenAi { api_key, model } => {
            let voice = non_empty_env("SHOAL_TTS_VOICE").unwrap_or_else(|| {
                if persona.openai_voice.is_empty() {
                    "marin".to_string()
                } else {
                    persona.openai_voice.clone()
                }
            });
            let speed = persona.speed.clamp(0.7, 1.4);
            let mut body = json!({
                "model": model,
                "voice": voice,
                "input": text,
                "response_format": "wav",
                "speed": speed,
            });
            if !persona.instructions.trim().is_empty()
                && model.contains("4o")
                && let Some(map) = body.as_object_mut()
            {
                map.insert(
                    "instructions".into(),
                    Value::String(persona.instructions.clone()),
                );
            }
            let bytes = http
                .post("https://api.openai.com/v1/audio/speech")
                .bearer_auth(api_key)
                .json(&body)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            Ok(SynthesizedAudio::Wav(bytes.to_vec()))
        }

        ResolvedBackend::ElevenLabs { api_key } => {
            let voice_id = non_empty_env("SHOAL_TTS_VOICE")
                .or_else(|| persona.elevenlabs_voice_id.clone())
                .unwrap_or_else(|| "21m00Tcm4TlvDq8ikWAM".to_string());
            let url = format!(
                "https://api.elevenlabs.io/v1/text-to-speech/{voice_id}?output_format=pcm_24000"
            );
            let bytes = http
                .post(url)
                .header("xi-api-key", api_key)
                .json(&json!({
                    "text": text,
                    "model_id": "eleven_flash_v2_5",
                    "voice_settings": {
                        "stability": 0.45,
                        "similarity_boost": 0.78,
                        "speed": persona.speed.clamp(0.75, 1.2)
                    }
                }))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            Ok(SynthesizedAudio::PcmI16 {
                bytes: bytes.to_vec(),
                sample_rate: 24_000,
            })
        }

        ResolvedBackend::Cartesia { api_key } => {
            let voice_id = non_empty_env("SHOAL_TTS_VOICE")
                .or_else(|| persona.cartesia_voice_id.clone())
                .unwrap_or_else(|| "a0e99841-438c-4a64-b679-ae501e7d6091".to_string());
            let bytes = http
                .post("https://api.cartesia.ai/tts/bytes")
                .header("X-API-Key", api_key)
                .header("Cartesia-Version", "2025-04-16")
                .json(&json!({
                    "model_id": "sonic-3",
                    "transcript": text,
                    "voice": {
                        "mode": "id",
                        "id": voice_id
                    },
                    "output_format": {
                        "container": "wav",
                        "encoding": "pcm_s16le",
                        "sample_rate": 24000
                    }
                }))
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?;
            Ok(SynthesizedAudio::Wav(bytes.to_vec()))
        }

        ResolvedBackend::Gemini { api_key, model } => {
            let voice = non_empty_env("SHOAL_TTS_VOICE").unwrap_or_else(|| {
                if persona.gemini_voice.is_empty() {
                    "Aoede".to_string()
                } else {
                    persona.gemini_voice.clone()
                }
            });
            let prompt = if persona.instructions.trim().is_empty() {
                text.to_string()
            } else {
                format!(
                    "Style direction ({}): {}",
                    persona.instructions.trim(),
                    text
                )
            };
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={api_key}"
            );
            let resp: Value = http
                .post(url)
                .json(&json!({
                    "contents": [{ "parts": [{ "text": prompt }] }],
                    "generationConfig": {
                        "responseModalities": ["AUDIO"],
                        "speechConfig": {
                            "voiceConfig": {
                                "prebuiltVoiceConfig": {
                                    "voiceName": voice
                                }
                            }
                        }
                    }
                }))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;

            let inline = resp
                .pointer("/candidates/0/content/parts/0/inlineData")
                .ok_or_else(|| anyhow!("Gemini TTS returned no inlineData audio part"))?;
            let b64 = inline
                .get("data")
                .and_then(|v| v.as_str())
                .ok_or_else(|| anyhow!("Gemini TTS inlineData missing base64 data"))?;
            let mime = inline
                .get("mimeType")
                .and_then(|v| v.as_str())
                .unwrap_or("audio/L16;codec=pcm;rate=24000");
            let decoded = base64::engine::general_purpose::STANDARD.decode(b64)?;
            if decoded.len() >= 12 && &decoded[0..4] == b"RIFF" {
                Ok(SynthesizedAudio::Wav(decoded))
            } else {
                let sample_rate = parse_pcm_rate(mime).unwrap_or(24_000);
                Ok(SynthesizedAudio::PcmI16 {
                    bytes: decoded,
                    sample_rate,
                })
            }
        }

        ResolvedBackend::NativeOs => Err(anyhow!("NativeOs handled directly")),
    }
}

fn parse_pcm_rate(mime: &str) -> Option<u32> {
    for part in mime.split(';') {
        let trimmed = part.trim();
        if let Some(v) = trimmed.strip_prefix("rate=")
            && let Ok(n) = v.trim().parse::<u32>()
        {
            return Some(n);
        }
    }
    None
}

fn sanitize_for_speech(raw: &str) -> String {
    raw.replace(['`', '*', '_', '#'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn native_fallback_label() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "macos-say"
    }
    #[cfg(target_os = "windows")]
    {
        "win-speech"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "linux-speech"
    }
}

#[cfg(target_os = "macos")]
fn installed_macos_voices() -> &'static Vec<String> {
    static VOICES: OnceLock<Vec<String>> = OnceLock::new();
    VOICES.get_or_init(|| {
        let Ok(out) = std::process::Command::new("/usr/bin/say")
            .arg("-v")
            .arg("?")
            .output()
        else {
            return Vec::new();
        };
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .lines()
            .filter_map(|line| {
                // Format: "Zoe (Premium)       en_US    # Hello..."
                let idx = line.find("  ")?;
                let name = line[..idx].trim();
                let rest = line[idx..].trim_start();
                if rest.starts_with("en_") {
                    Some(name.to_string())
                } else {
                    None
                }
            })
            .collect()
    })
}

#[cfg(target_os = "macos")]
fn pick_best_macos_voice(hint: Option<&str>) -> Option<String> {
    let voices = installed_macos_voices();
    if voices.is_empty() {
        return None;
    }
    if let Some(h) = hint {
        let hl = h.to_ascii_lowercase();
        // Prefer Premium -> Enhanced -> Exact matching hint
        for tier in ["(premium)", "(enhanced)", ""] {
            if let Some(found) = voices.iter().find(|v| {
                let vl = v.to_ascii_lowercase();
                vl.starts_with(&hl) && (tier.is_empty() || vl.contains(tier))
            }) {
                return Some(found.clone());
            }
        }
    }
    // Otherwise pick any installed Premium/Enhanced English voice over compact Samantha
    for tier in ["(premium)", "(enhanced)"] {
        if let Some(found) = voices
            .iter()
            .find(|v| v.to_ascii_lowercase().contains(tier))
        {
            return Some(found.clone());
        }
    }
    None
}

async fn speak_native_os(text: &str, persona: &VoicePersona, interrupt: &Arc<AtomicBool>) {
    #[cfg(target_os = "macos")]
    let mut child = {
        let rate = ((182.0 * persona.speed.clamp(0.75, 1.35)).round() as u32).to_string();
        let mut cmd = tokio::process::Command::new("/usr/bin/say");
        if let Some(voice_name) = pick_best_macos_voice(persona.os_voice.as_deref()) {
            cmd.arg("-v").arg(voice_name);
        }
        cmd.arg("-r").arg(rate).arg(text);
        match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                warn!("macOS say failed: {err}");
                return;
            }
        }
    };

    #[cfg(target_os = "windows")]
    let mut child = {
        let escaped = text.replace('\'', "''");
        let rate_delta = ((persona.speed - 1.0) * 6.0).round().clamp(-3.0, 3.0) as i32;
        let ps = format!(
            "Add-Type -AssemblyName System.Speech; $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; $s.Rate = {rate_delta}; $s.Speak('{escaped}');"
        );
        let mut cmd = tokio::process::Command::new("powershell");
        cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]);
        match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                warn!("Windows speech failed: {err}");
                return;
            }
        }
    };

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let mut child = {
        let _ = persona;
        match tokio::process::Command::new("spd-say")
            .arg("-w")
            .arg(text)
            .spawn()
            .or_else(|_| tokio::process::Command::new("espeak-ng").arg(text).spawn())
        {
            Ok(c) => c,
            Err(err) => {
                warn!("Linux speech failed: {err}");
                return;
            }
        }
    };

    loop {
        if interrupt.load(Ordering::Relaxed) {
            let _ = child.kill().await;
            break;
        }
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => tokio::time::sleep(Duration::from_millis(35)).await,
        }
    }
}
