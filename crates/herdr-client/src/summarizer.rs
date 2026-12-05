use crate::enricher::{AgentContext, truncate_chars};
use crate::types::{AgentState, Terminal};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};

/// Result from the optional Tier-1 ultra-fast cloud/HTTP micro-summarizer.
#[derive(Debug, Clone)]
pub struct SummaryUpdate {
    pub headline: String,
    pub summary: String,
    pub provider: &'static str,
}

#[derive(Debug, Clone)]
enum Backend {
    OpenAiCompat {
        url: String,
        api_key: String,
        model: String,
        label: &'static str,
    },
    Gemini {
        api_key: String,
        model: String,
    },
    Anthropic {
        api_key: String,
        model: String,
    },
}

/// Cross-platform, zero-local-model-required ultra-fast rolling summarizer.
///
/// Auto-detects any configured fast API (`SHOAL_SUMMARY_URL`, `GROQ_API_KEY`, `GEMINI_API_KEY`,
/// `ANTHROPIC_API_KEY`, or `OPENAI_API_KEY`), caps generation to ~60 output tokens for sub-300ms
/// latency, and caches results by `(address, turn, content_hash)` so idle terminals never re-run.
#[derive(Clone)]
pub struct RollingSummarizer {
    http: reqwest::Client,
    backend: Option<Backend>,
    cache: Arc<Mutex<HashMap<(String, u64, u64), SummaryUpdate>>>,
    rolling: Arc<Mutex<HashMap<String, String>>>,
}

impl RollingSummarizer {
    pub fn from_env() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let backend = detect_backend();
        if let Some(ref b) = backend {
            debug!(provider = b.label(), "Tier-1 rolling summarizer enabled");
        } else {
            debug!("Tier-1 summarizer: no API key detected; using instant Tier-0 parser");
        }

        Self {
            http,
            backend,
            cache: Arc::new(Mutex::new(HashMap::new())),
            rolling: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.backend.is_some()
    }

    pub fn provider_label(&self) -> &'static str {
        self.backend.as_ref().map(|b| b.label()).unwrap_or("tier-0")
    }

    /// Return a cached summary if `(address, turn, content_hash)` was already summarized,
    /// otherwise invoke the fast micro-API asynchronously and store the rolling digest.
    pub async fn summarize(
        &self,
        terminal: &Terminal,
        ctx: &AgentContext,
        repo_hint: Option<&str>,
    ) -> Option<SummaryUpdate> {
        let backend = self.backend.as_ref()?;
        let key = (terminal.address.clone(), terminal.turn, ctx.content_hash);
        if let Some(cached) = self.cache.lock().get(&key).cloned() {
            return Some(cached);
        }

        let prev_digest = self.rolling.lock().get(&terminal.address).cloned();
        let prompt = build_prompt(terminal, ctx, prev_digest.as_deref(), repo_hint);

        let raw_text = match call_backend(&self.http, backend, &prompt).await {
            Ok(t) => t,
            Err(err) => {
                warn!(provider = backend.label(), "Tier-1 summary call failed: {err}");
                return None;
            }
        };

        let parsed = parse_summary_response(&raw_text, backend.label())?;
        self.cache.lock().insert(key, parsed.clone());
        self.rolling
            .lock()
            .insert(terminal.address.clone(), parsed.summary.clone());
        Some(parsed)
    }
}

impl Backend {
    fn label(&self) -> &'static str {
        match self {
            Backend::OpenAiCompat { label, .. } => label,
            Backend::Gemini { .. } => "gemini-flash-lite",
            Backend::Anthropic { .. } => "claude-haiku",
        }
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn detect_backend() -> Option<Backend> {
    if let Some(url) = non_empty_env("SHOAL_SUMMARY_URL") {
        let api_key = non_empty_env("SHOAL_SUMMARY_API_KEY").unwrap_or_default();
        let model = non_empty_env("SHOAL_SUMMARY_MODEL")
            .unwrap_or_else(|| "llama-3.1-8b-instant".to_string());
        return Some(Backend::OpenAiCompat {
            url,
            api_key,
            model,
            label: "custom-llm",
        });
    }
    if let Some(api_key) = non_empty_env("GROQ_API_KEY") {
        let model = non_empty_env("SHOAL_SUMMARY_MODEL")
            .unwrap_or_else(|| "llama-3.1-8b-instant".to_string());
        return Some(Backend::OpenAiCompat {
            url: "https://api.groq.com/openai/v1/chat/completions".into(),
            api_key,
            model,
            label: "groq",
        });
    }
    if let Some(api_key) = non_empty_env("GEMINI_API_KEY").or_else(|| non_empty_env("GOOGLE_API_KEY")) {
        let model = non_empty_env("SHOAL_SUMMARY_MODEL")
            .unwrap_or_else(|| "gemini-2.5-flash-lite".to_string());
        return Some(Backend::Gemini { api_key, model });
    }
    if let Some(api_key) = non_empty_env("ANTHROPIC_API_KEY") {
        let model = non_empty_env("SHOAL_SUMMARY_MODEL")
            .unwrap_or_else(|| "claude-haiku-4-5-20251001".to_string());
        return Some(Backend::Anthropic { api_key, model });
    }
    if let Some(api_key) = non_empty_env("OPENAI_API_KEY") {
        let model = non_empty_env("SHOAL_SUMMARY_MODEL").unwrap_or_else(|| "gpt-4o-mini".to_string());
        return Some(Backend::OpenAiCompat {
            url: "https://api.openai.com/v1/chat/completions".into(),
            api_key,
            model,
            label: "openai",
        });
    }
    None
}

fn build_prompt(
    terminal: &Terminal,
    ctx: &AgentContext,
    prev_digest: Option<&str>,
    repo_hint: Option<&str>,
) -> String {
    let state_word = match terminal.effective_state() {
        AgentState::Blocked => "WAITING FOR USER APPROVAL/INPUT",
        AgentState::Error => "ERROR",
        AgentState::DoneUnread | AgentState::DoneRead => "FINISHED TURN",
        AgentState::Working => "CURRENTLY WORKING",
        _ => "IDLE",
    };

    let mut tail = ctx.snippet_lines.join("\n");
    if tail.len() < 120 && !ctx.raw_tail.is_empty() {
        let fallback: Vec<&str> = ctx
            .raw_tail
            .iter()
            .rev()
            .take(18)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        tail = fallback.join("\n");
    }
    let tail = truncate_chars(&tail, 1600);

    let mut out = format!(
        "Summarize this coding agent terminal state in strict JSON ONLY: {{\"headline\":\"<=9 words\",\"summary\":\"1-2 crisp natural sentences suitable to display and read aloud, stating what has been accomplished so far and what it needs right now\"}}.\n\
         Agent: {} ({})\nState: {}\nTurn: {}\n",
        terminal.display_name(),
        terminal.app_name(),
        state_word,
        terminal.turn,
    );
    if let Some(repo) = repo_hint {
        out.push_str(&format!("Git: {repo}\n"));
    }
    if let Some(prev) = prev_digest {
        out.push_str(&format!("Previous summary: {prev}\n"));
    }
    out.push_str("Recent terminal output:\n");
    out.push_str(&tail);
    out
}

async fn call_backend(
    http: &reqwest::Client,
    backend: &Backend,
    prompt: &str,
) -> anyhow::Result<String> {
    match backend {
        Backend::OpenAiCompat {
            url,
            api_key,
            model,
            ..
        } => {
            let mut req = http.post(url).json(&json!({
                "model": model,
                "temperature": 0.1,
                "max_tokens": 90,
                "messages": [
                    { "role": "system", "content": "Return compact valid JSON with keys headline and summary. No markdown fences." },
                    { "role": "user", "content": prompt }
                ]
            }));
            if !api_key.is_empty() {
                req = req.bearer_auth(api_key);
            }
            let val: serde_json::Value = req.send().await?.error_for_status()?.json().await?;
            let text = val
                .pointer("/choices/0/message/content")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            Ok(text)
        }
        Backend::Gemini { api_key, model } => {
            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent?key={api_key}"
            );
            let val: serde_json::Value = http
                .post(url)
                .json(&json!({
                    "contents": [{ "parts": [{ "text": prompt }] }],
                    "generationConfig": {
                        "temperature": 0.1,
                        "maxOutputTokens": 90,
                        "responseMimeType": "application/json"
                    }
                }))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let text = val
                .pointer("/candidates/0/content/parts/0/text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            Ok(text)
        }
        Backend::Anthropic { api_key, model } => {
            let val: serde_json::Value = http
                .post("https://api.anthropic.com/v1/messages")
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .json(&json!({
                    "model": model,
                    "max_tokens": 90,
                    "temperature": 0.1,
                    "system": "Return compact valid JSON with keys headline and summary. No markdown fences.",
                    "messages": [{ "role": "user", "content": prompt }]
                }))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            let text = val
                .pointer("/content/0/text")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            Ok(text)
        }
    }
}

#[derive(Deserialize)]
struct RawSummaryJson {
    #[serde(default)]
    headline: String,
    #[serde(default)]
    summary: String,
}

fn parse_summary_response(raw: &str, provider: &'static str) -> Option<SummaryUpdate> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    if let Some(start) = trimmed.find('{')
        && let Some(end) = trimmed.rfind('}')
        && end > start
        && let Ok(parsed) = serde_json::from_str::<RawSummaryJson>(&trimmed[start..=end])
    {
        let headline = truncate_chars(parsed.headline.trim(), 78);
        let summary = truncate_chars(parsed.summary.trim(), 240);
        if !summary.is_empty() {
            return Some(SummaryUpdate {
                headline: if headline.is_empty() {
                    truncate_chars(&summary, 72)
                } else {
                    headline
                },
                summary,
                provider,
            });
        }
    }
    if !trimmed.is_empty() {
        let clean = trimmed.replace('\n', " ");
        return Some(SummaryUpdate {
            headline: truncate_chars(&clean, 72),
            summary: truncate_chars(&clean, 220),
            provider,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_json_summary() {
        let raw = "```json\n{\"headline\":\"Auth middleware updated\",\"summary\":\"Refactored JWT refresh logic and all 18 tests passed. Waiting to push branch.\"}\n```";
        let out = parse_summary_response(raw, "groq").expect("should parse");
        assert_eq!(out.headline, "Auth middleware updated");
        assert!(out.summary.contains("18 tests passed"));
    }
}
