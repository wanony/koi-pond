//! Cross-platform Voice Input (STT), Configurable Voice Personas, and Calm Multi-Provider TTS engine.

pub mod audio;
pub mod personas;
pub mod stt;
pub mod tts;

pub use personas::{SpeechRole, VoiceConfig, VoicePersona, voices_clips_dir, voices_config_path};
pub use stt::{SttClient, VoiceIntent, parse_voice_intent};
pub use tts::{SpeechPriority, SpeechSpeaker};

use audio::MicRecorder;
use parking_lot::Mutex;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use tokio::sync::mpsc;

/// Asynchronous voice results polled cleanly by the GPUI workspace thread.
#[derive(Debug, Clone)]
pub enum VoiceEvent {
    Intent(VoiceIntent),
    TranscriptPreview(String),
    StatusNote(String),
}

/// Non-blocking handle owned by GPUI for push-to-talk mic capture & calm TTS briefings.
pub struct VoiceController {
    rt: tokio::runtime::Handle,
    stt: SttClient,
    speaker: SpeechSpeaker,
    recorder: Mutex<Option<MicRecorder>>,
    mic_level: Arc<AtomicU32>,
    listening: Arc<AtomicBool>,
    auto_speak: AtomicBool,
    tx_ev: mpsc::UnboundedSender<VoiceEvent>,
    rx_ev: Mutex<mpsc::UnboundedReceiver<VoiceEvent>>,
}

impl VoiceController {
    pub fn new(rt: tokio::runtime::Handle) -> Self {
        let stt = SttClient::from_env();
        let speaker = SpeechSpeaker::spawn(&rt);
        let (tx_ev, rx_ev) = mpsc::unbounded_channel();
        Self {
            rt,
            stt,
            speaker,
            recorder: Mutex::new(None),
            mic_level: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            listening: Arc::new(AtomicBool::new(false)),
            auto_speak: AtomicBool::new(false),
            tx_ev,
            rx_ev: Mutex::new(rx_ev),
        }
    }

    pub fn is_listening(&self) -> bool {
        self.listening.load(Ordering::Relaxed)
    }

    pub fn is_speaking(&self) -> bool {
        self.speaker.is_speaking()
    }

    pub fn auto_speak(&self) -> bool {
        self.auto_speak.load(Ordering::Relaxed)
    }

    pub fn toggle_auto_speak(&self) -> bool {
        let next = !self.auto_speak.load(Ordering::Relaxed);
        self.auto_speak.store(next, Ordering::Relaxed);
        self.speaker.set_muted(!next);
        next
    }

    pub fn is_muted(&self) -> bool {
        self.speaker.is_muted()
    }

    pub fn set_muted(&self, muted: bool) {
        self.speaker.set_muted(muted);
    }

    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.mic_level.load(Ordering::Relaxed))
    }

    pub fn stt_label(&self) -> &'static str {
        self.stt.provider_label()
    }

    pub fn tts_label(&self) -> &'static str {
        self.speaker.provider_label()
    }

    pub fn cast_mode(&self) -> bool {
        self.speaker.config_snapshot().cast_mode
    }

    pub fn personas(&self) -> Vec<VoicePersona> {
        self.speaker.config_snapshot().personas
    }

    pub fn active_persona_id(&self) -> String {
        self.speaker.config_snapshot().active().id
    }

    /// Compact `(seal, short_name)` badge for the dock/header voice pill.
    pub fn active_voice_badge(&self) -> (String, String) {
        let cfg = self.speaker.config_snapshot();
        if cfg.cast_mode {
            ("西".into(), "Cast".into())
        } else {
            let p = cfg.active();
            (p.seal, p.name)
        }
    }

    /// Cycles through configured voice personas → Xiyouji Cast Mode and plays a quick live preview.
    pub fn cycle_voice_mode_and_preview(&self) -> String {
        let (label, preview, is_cast) = self.speaker.cycle_mode();
        let backend = self.speaker.provider_label();
        let sample = if is_cast {
            "Xiyouji Cast mode enabled. Sun Wukong will handle blockers, Bajie announces finished turns, and Sanzang keeps the courtyard calm.".to_string()
        } else {
            preview.preview_text()
        };
        self.speak_preview_as(&preview.id, sample);
        if is_cast {
            format!("Voice: Xiyouji Cast · Wukong / Bajie / Sanzang ({backend})")
        } else {
            format!("Voice: {label} ({backend})")
        }
    }

    pub fn select_persona_and_preview(&self, id: &str) -> Option<String> {
        let p = self.speaker.select_persona(id)?;
        let backend = self.speaker.provider_label();
        self.speak_preview_as(&p.id, p.preview_text());
        Some(format!("Voice: {} ({backend})", p.name))
    }

    pub fn toggle_cast_mode_and_preview(&self) -> String {
        let (on, preview) = self.speaker.toggle_cast_mode();
        let backend = self.speaker.provider_label();
        if on {
            self.speak_preview_as(
                &preview.id,
                "Xiyouji Cast mode on. Wukong watches blockers, Bajie calls ready turns, and Sanzang briefs the pond.".into(),
            );
            format!("Xiyouji Cast Mode ON ({backend})")
        } else {
            self.speak_preview_as(&preview.id, preview.preview_text());
            format!("Single Voice: {} ({backend})", preview.name)
        }
    }

    pub fn reload_voices(&self) -> String {
        let cfg = self.speaker.reload_config();
        let backend = self.speaker.provider_label();
        format!(
            "Reloaded {} voices from voices.json ({backend})",
            cfg.personas.len()
        )
    }

    fn speak_preview_as(&self, persona_id: &str, text: String) {
        let was_muted = self.speaker.is_muted();
        self.speaker.set_muted(false);
        self.speaker.interrupt_now();
        self.speaker.enqueue(
            SpeechPriority::Manual,
            SpeechRole::Default,
            Some(persona_id.to_string()),
            text,
            false,
        );
        if was_muted && !self.auto_speak.load(Ordering::Relaxed) {
            // Keep preview audible; auto-speak remains gated by `self.auto_speak`
        }
    }

    /// Toggle push-to-talk recording cleanly from a GPUI click or keyboard shortcut.
    pub fn toggle_listening(&self) {
        if self.is_listening() {
            self.stop_listening();
        } else {
            self.start_listening();
        }
    }

    pub fn start_listening(&self) {
        if self.is_listening() {
            return;
        }
        self.speaker.interrupt_now();
        match MicRecorder::start(Arc::clone(&self.mic_level)) {
            Ok(rec) => {
                *self.recorder.lock() = Some(rec);
                self.listening.store(true, Ordering::Relaxed);
                let _ = self.tx_ev.send(VoiceEvent::StatusNote(format!(
                    "Listening ({})… click mic again to send",
                    self.stt.provider_label()
                )));
            }
            Err(err) => {
                let _ = self
                    .tx_ev
                    .send(VoiceEvent::StatusNote(format!("Mic unavailable: {err}")));
            }
        }
    }

    pub fn stop_listening(&self) {
        let rec = self.recorder.lock().take();
        self.listening.store(false, Ordering::Relaxed);
        let Some(rec) = rec else {
            return;
        };
        let wav = rec.stop_to_wav();
        let stt = self.stt.clone();
        let tx = self.tx_ev.clone();
        let _ = tx.send(VoiceEvent::StatusNote("Transcribing…".into()));

        self.rt.spawn(async move {
            match stt.transcribe_wav(wav).await {
                Ok(text) => {
                    if let Some(intent) = parse_voice_intent(&text) {
                        let _ = tx.send(VoiceEvent::TranscriptPreview(text));
                        let _ = tx.send(VoiceEvent::Intent(intent));
                    } else {
                        let _ = tx.send(VoiceEvent::StatusNote("Didn't catch any speech".into()));
                    }
                }
                Err(err) => {
                    let _ = tx.send(VoiceEvent::StatusNote(format!("{err}")));
                }
            }
        });
    }

    pub fn speak(&self, priority: SpeechPriority, text: String, chime: bool) {
        self.speak_with_role(priority, SpeechRole::Default, text, chime);
    }

    pub fn speak_with_role(
        &self,
        priority: SpeechPriority,
        role: SpeechRole,
        text: String,
        chime: bool,
    ) {
        self.speaker.enqueue(priority, role, None, text, chime);
    }

    pub fn speak_now_manual(&self, text: String) {
        self.speak_now_manual_with_role(SpeechRole::Default, text);
    }

    pub fn speak_now_manual_with_role(&self, role: SpeechRole, text: String) {
        self.speaker.set_muted(false);
        self.speaker.interrupt_now();
        self.speaker
            .enqueue(SpeechPriority::Manual, role, None, text, false);
    }

    pub fn interrupt_speech(&self) {
        self.speaker.interrupt_now();
    }

    pub fn drain_events(&self) -> Vec<VoiceEvent> {
        let mut rx = self.rx_ev.lock();
        let mut out = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            out.push(ev);
        }
        out
    }
}
