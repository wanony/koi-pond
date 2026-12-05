use anyhow::{Result, anyhow};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use std::time::Duration;

/// Interpreted user speech command or prompt routed into the Shoal workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceIntent {
    Approve,
    Deny,
    NextAgent,
    PrevAgent,
    OpenInspector,
    OpenChanges,
    CloseInspector,
    ReadSummary,
    ToggleMute,
    Prompt(String),
}

#[derive(Debug, Clone)]
struct SttConfig {
    url: String,
    api_key: String,
    model: String,
    label: &'static str,
}

#[derive(Clone)]
pub struct SttClient {
    http: reqwest::Client,
    cfg: Option<SttConfig>,
}

impl SttClient {
    pub fn from_env() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            cfg: detect_stt(),
        }
    }

    pub fn is_configured(&self) -> bool {
        self.cfg.is_some()
    }

    pub fn provider_label(&self) -> &'static str {
        self.cfg.as_ref().map(|c| c.label).unwrap_or("unconfigured")
    }

    pub async fn transcribe_wav(&self, wav_bytes: Vec<u8>) -> Result<String> {
        let Some(cfg) = &self.cfg else {
            return Err(anyhow!(
                "Set GROQ_API_KEY, OPENAI_API_KEY, or SHOAL_STT_URL to enable voice transcription"
            ));
        };
        if wav_bytes.len() <= 44 + 1600 {
            return Ok(String::new());
        }

        let file_part = Part::bytes(wav_bytes)
            .file_name("shoal-voice.wav")
            .mime_str("audio/wav")?;
        let form = Form::new()
            .part("file", file_part)
            .text("model", cfg.model.clone())
            .text("response_format", "json");

        let mut req = self.http.post(&cfg.url).multipart(form);
        if !cfg.api_key.is_empty() {
            req = req.bearer_auth(&cfg.api_key);
        }

        #[derive(Deserialize)]
        struct SttResp {
            #[serde(default)]
            text: String,
        }

        let resp: SttResp = req.send().await?.error_for_status()?.json().await?;
        Ok(resp.text.trim().to_string())
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn detect_stt() -> Option<SttConfig> {
    if let Some(url) = non_empty_env("SHOAL_STT_URL") {
        let api_key = non_empty_env("SHOAL_STT_API_KEY").unwrap_or_default();
        let model = non_empty_env("SHOAL_STT_MODEL")
            .unwrap_or_else(|| "whisper-large-v3-turbo".to_string());
        return Some(SttConfig {
            url,
            api_key,
            model,
            label: "custom-stt",
        });
    }
    if let Some(api_key) = non_empty_env("GROQ_API_KEY") {
        let model = non_empty_env("SHOAL_STT_MODEL")
            .unwrap_or_else(|| "whisper-large-v3-turbo".to_string());
        return Some(SttConfig {
            url: "https://api.groq.com/openai/v1/audio/transcriptions".into(),
            api_key,
            model,
            label: "groq-whisper",
        });
    }
    if let Some(api_key) = non_empty_env("OPENAI_API_KEY") {
        let model = non_empty_env("SHOAL_STT_MODEL")
            .unwrap_or_else(|| "gpt-4o-mini-transcribe".to_string());
        return Some(SttConfig {
            url: "https://api.openai.com/v1/audio/transcriptions".into(),
            api_key,
            model,
            label: "openai-stt",
        });
    }
    None
}

/// Deterministic fast pond command router before falling back to an agent prompt.
pub fn parse_voice_intent(transcript: &str) -> Option<VoiceIntent> {
    let trimmed = transcript.trim();
    if trimmed.is_empty() {
        return None;
    }
    let norm: String = trimmed
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");

    match norm.as_str() {
        "approve" | "yes" | "allow" | "confirm" | "go ahead" | "approve it" => {
            Some(VoiceIntent::Approve)
        }
        "deny" | "reject" | "cancel" | "no" | "stop" => Some(VoiceIntent::Deny),
        "next" | "next agent" | "next koi" => Some(VoiceIntent::NextAgent),
        "previous" | "prev" | "previous agent" | "previous koi" => Some(VoiceIntent::PrevAgent),
        "open" | "inspect" | "show terminal" | "open terminal" => Some(VoiceIntent::OpenInspector),
        "open changes" | "show changes" | "show diff" | "open diff" | "show diffs" => {
            Some(VoiceIntent::OpenChanges)
        }
        "close" | "back to pond" | "hide" | "close inspector" => Some(VoiceIntent::CloseInspector),
        "repeat" | "read summary" | "what happened" | "status" | "summarize" => {
            Some(VoiceIntent::ReadSummary)
        }
        "mute" | "unmute" | "quiet" | "silence" => Some(VoiceIntent::ToggleMute),
        _ => Some(VoiceIntent::Prompt(trimmed.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_pond_voice_commands_and_prompts() {
        assert_eq!(parse_voice_intent("Approve!"), Some(VoiceIntent::Approve));
        assert_eq!(parse_voice_intent("next koi."), Some(VoiceIntent::NextAgent));
        assert_eq!(parse_voice_intent("show diff"), Some(VoiceIntent::OpenChanges));
        assert_eq!(
            parse_voice_intent("Fix the portrait padding in workspace.rs"),
            Some(VoiceIntent::Prompt(
                "Fix the portrait padding in workspace.rs".into()
            ))
        );
    }
}
