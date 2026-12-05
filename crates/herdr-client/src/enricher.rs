use crate::types::{AgentState, Terminal};
use regex::Regex;
use std::sync::OnceLock;

/// Categorizes what an agent wants from the user or has ready to review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextKind {
    Permission,
    Question,
    Auth,
    Error,
    ReadySummary,
    WorkingActivity,
    Idle,
}

impl ContextKind {
    pub fn badge(self) -> &'static str {
        match self {
            Self::Permission => "PERMISSION",
            Self::Question => "QUESTION",
            Self::Auth => "AUTH",
            Self::Error => "ERROR",
            Self::ReadySummary => "READY",
            Self::WorkingActivity => "ACTIVE",
            Self::Idle => "IDLE",
        }
    }
}

/// One-click action inferred from agent state and live screen contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickAction {
    /// Send named keys via `terminal.keys`.
    Keys {
        label: String,
        keys: Vec<String>,
        emphasis: ActionEmphasis,
    },
    /// Send text + Enter via `terminal.send(..., force: true)`.
    Send {
        label: String,
        text: String,
        emphasis: ActionEmphasis,
    },
    /// Send interrupt (`terminal.interrupt`).
    Interrupt { label: String },
    /// Mark current turn as seen via `herdr.seen`.
    MarkSeen { label: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionEmphasis {
    Primary,
    Secondary,
    Danger,
}

/// Extracted human-readable summary of what an agent is asking or has finished.
#[derive(Debug, Clone, Default)]
pub struct AgentContext {
    pub kind: Option<ContextKind>,
    pub headline: String,
    /// Multi-sentence rolling digest ("what has been done so far + what it needs right now"),
    /// populated instantaneously by Tier-0 heuristics and optionally upgraded by Tier-1 micro-LLM.
    pub summary: String,
    pub summary_provider: Option<String>,
    pub snippet_lines: Vec<String>,
    pub raw_tail: Vec<String>,
    pub quick_actions: Vec<QuickAction>,
    pub updated_ms: u64,
    pub turn_captured: u64,
    pub content_hash: u64,
}

fn ansi_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")
            .expect("valid ansi regex")
    })
}

pub fn strip_ansi(input: &str) -> String {
    ansi_regex().replace_all(input, "").into_owned()
}

fn mouse_noise_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:\[<?\d+(?:;\d+)*[Mm]|(?:^|;|\d+)[Mm]\[\d+(?:;\d+)*|;\d+;\d+[Mm])")
            .expect("valid mouse noise regex")
    })
}

/// Filters out decorative TUI borders, empty rows, and noisy CLI footers.
fn is_chrome_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return true;
    }
    let total_chars = trimmed.chars().count();
    let rule_chars = trimmed
        .chars()
        .filter(|c| {
            matches!(
                c,
                '─' | '━' | '═' | '│' | '┃' | '╭' | '╮' | '╰' | '╯' | '┌' | '┐' | '└' | '┘'
                    | '├' | '┤' | '┬' | '┴' | '┼' | '-' | '=' | '_' | ' ' | '·' | '•'
            )
        })
        .count();
    // Pure box-drawing or titled divider banners (e.g., `────── Session Name ──`)
    if rule_chars == total_chars || (total_chars >= 12 && rule_chars * 10 >= total_chars * 4 && trimmed.starts_with(['─', '━', '═'])) {
        return true;
    }
    // Stray SGR mouse escape fragments echoed into prompt
    if mouse_noise_regex().is_match(trimmed) {
        let stripped = mouse_noise_regex().replace_all(trimmed, "");
        if stripped.trim().len() < 4 {
            return true;
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    // Common CLI status footers (Claude Code, Codex, Gemini CLI)
    if lower.contains("? for shortcuts")
        || lower.contains("shift+tab to cycle")
        || lower.contains("bypass permissions on")
        || lower.contains("esc to interrupt")
        || lower.contains("ctrl+c to cancel")
        || lower.contains("context left")
        || lower.contains("/clear to save")
        || lower.contains("idlecompaction")
        || lower.contains("new task?")
        || (lower.starts_with("ps ") && trimmed.ends_with('>'))
        || lower == ">"
        || lower == "❯"
        || lower == "$"
    {
        return true;
    }
    false
}

fn clean_line(line: &str) -> String {
    let demoused = mouse_noise_regex().replace_all(line, "");
    demoused
        .trim()
        .trim_matches(|c| matches!(c, '│' | '┃' | '║'))
        .trim()
        .to_string()
}

/// Extract structured "what does it want / what's ready?" context from OSC 7501 + `terminal.read`.
pub fn extract_context(terminal: &Terminal, screen_text: &str, now_ms: u64) -> AgentContext {
    let cleaned_screen = strip_ansi(screen_text);
    let raw_lines: Vec<String> = cleaned_screen
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect();

    // Keep the last 40 non-empty raw lines for full preview fallback
    let raw_tail: Vec<String> = raw_lines
        .iter()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(40)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    // Substantive lines near the bottom of the screen
    let substantive: Vec<String> = raw_lines
        .iter()
        .map(|l| clean_line(l))
        .filter(|l| !is_chrome_line(l))
        .collect();

    let state = terminal.effective_state();
    let osc_kind = terminal
        .status
        .as_ref()
        .and_then(|s| s.kind.as_deref())
        .unwrap_or("");
    let osc_title = terminal
        .status
        .as_ref()
        .map(|s| s.title.trim())
        .unwrap_or("");
    let osc_msg = terminal.status.as_ref().map(|s| s.msg.trim()).unwrap_or("");

    let tail_window: Vec<String> = substantive
        .iter()
        .rev()
        .take(14)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let tail_joined = tail_window.join("\n").to_ascii_lowercase();

    let mut kind = match state {
        AgentState::Error => Some(ContextKind::Error),
        AgentState::Blocked => Some(match osc_kind {
            "permission" => ContextKind::Permission,
            "question" => ContextKind::Question,
            "auth" => ContextKind::Auth,
            _ => infer_blocked_kind(&tail_joined),
        }),
        AgentState::DoneUnread | AgentState::DoneRead => Some(ContextKind::ReadySummary),
        AgentState::Working => Some(ContextKind::WorkingActivity),
        AgentState::Idle | AgentState::Shell | AgentState::Finished => Some(ContextKind::Idle),
    };

    // Even if an agent hasn't sent OSC 7501 `blocked`, detect obvious permission prompts on screen.
    if matches!(state, AgentState::Idle | AgentState::Working)
        && looks_like_permission_prompt(&tail_joined)
    {
        kind = Some(ContextKind::Permission);
    }

    let mut snippet_lines: Vec<String> = Vec::new();
    if !osc_title.is_empty() {
        snippet_lines.push(osc_title.to_string());
    }
    if !osc_msg.is_empty() && osc_msg != osc_title {
        snippet_lines.push(osc_msg.to_string());
    }

    let screen_pick_count = match kind {
        Some(ContextKind::Permission | ContextKind::Question | ContextKind::Error) => 6,
        Some(ContextKind::ReadySummary) => 5,
        _ => 3,
    };

    for line in tail_window
        .iter()
        .rev()
        .take(screen_pick_count)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if !snippet_lines.iter().any(|existing| existing == &line) {
            snippet_lines.push(truncate_chars(&line, 140));
        }
    }

    let headline = if !osc_title.is_empty() {
        truncate_chars(osc_title, 96)
    } else if !osc_msg.is_empty() {
        truncate_chars(osc_msg, 96)
    } else {
        pick_headline(kind, &tail_window, terminal)
    };

    let summary = build_tier0_summary(terminal, kind, &headline, &tail_window, osc_msg);
    let content_hash = hash_lines(&snippet_lines, &headline, terminal.turn);

    let quick_actions = build_quick_actions(state, kind, &tail_joined);

    AgentContext {
        kind,
        headline,
        summary,
        summary_provider: None,
        snippet_lines,
        raw_tail,
        quick_actions,
        updated_ms: now_ms,
        turn_captured: terminal.turn,
        content_hash,
    }
}

fn hash_lines(lines: &[String], headline: &str, turn: u64) -> u64 {
    let mut h: u64 = 14695981039346656037u64 ^ turn;
    for b in headline.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    for line in lines {
        for b in line.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(1099511628211);
        }
    }
    h
}

/// Instant (<1ms) deterministic multi-sentence briefing so the Colophon Dock and TTS
/// have crisp, natural summaries even without any external API key.
fn build_tier0_summary(
    terminal: &Terminal,
    kind: Option<ContextKind>,
    headline: &str,
    tail_window: &[String],
    osc_msg: &str,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let is_choice = |l: &str| {
        let t = l.trim_start_matches(['❯', '>', '•', '-', ' ']);
        t.starts_with("1.") || t.starts_with("2.") || t.starts_with("3.") || t.eq_ignore_ascii_case("yes") || t.eq_ignore_ascii_case("no")
    };

    if matches!(kind, Some(ContextKind::Permission)) {
        // Look for the actual command or tool being requested above the "Do you want to proceed?" line
        let cmd_line = tail_window
            .iter()
            .rev()
            .find(|l| {
                let lo = l.to_ascii_lowercase();
                !is_choice(l)
                    && !lo.contains("do you want to proceed")
                    && !lo.contains("allow once")
                    && !lo.contains("bash command")
                    && l.len() > 5
            })
            .cloned();
        if let Some(cmd) = cmd_line {
            parts.push(format!(
                "Waiting for approval to run `{}`.",
                truncate_chars(cmd.trim(), 90)
            ));
        } else {
            parts.push(format!("Waiting for approval: {}.", truncate_chars(headline, 110)));
        }
        return parts.join(" ");
    }

    if !osc_msg.is_empty() && osc_msg != headline {
        parts.push(truncate_chars(osc_msg, 140));
    }

    // Collect up to 2 substantive prose/result lines from the tail
    let prose: Vec<String> = tail_window
        .iter()
        .rev()
        .filter(|l| !is_choice(l) && l.len() > 10)
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();

    for line in prose {
        let clean = line.trim().trim_end_matches('.');
        if !clean.is_empty() && !parts.iter().any(|p| p.contains(clean)) {
            parts.push(format!("{clean}."));
        }
        if parts.len() >= 2 {
            break;
        }
    }

    if parts.is_empty() {
        let fallback = if !headline.is_empty() {
            headline.to_string()
        } else {
            format!("{} in {}", terminal.app_name(), terminal.project_name())
        };
        truncate_chars(&fallback, 200)
    } else {
        truncate_chars(&parts.join(" "), 220)
    }
}

fn infer_blocked_kind(tail_lower: &str) -> ContextKind {
    if looks_like_permission_prompt(tail_lower) {
        ContextKind::Permission
    } else if tail_lower.contains("login")
        || tail_lower.contains("authenticate")
        || tail_lower.contains("api key")
        || tail_lower.contains("sign in")
    {
        ContextKind::Auth
    } else if tail_lower.contains("error:") || tail_lower.contains("failed") {
        ContextKind::Error
    } else {
        ContextKind::Question
    }
}

fn looks_like_permission_prompt(tail_lower: &str) -> bool {
    tail_lower.contains("do you want to proceed")
        || tail_lower.contains("allow once")
        || tail_lower.contains("allow for this session")
        || tail_lower.contains("always allow")
        || tail_lower.contains("approve this")
        || tail_lower.contains("confirm execution")
        || tail_lower.contains("[y/n]")
        || tail_lower.contains("(y/n)")
        || (tail_lower.contains("1. yes") && tail_lower.contains("no"))
}

fn pick_headline(
    kind: Option<ContextKind>,
    tail_window: &[String],
    terminal: &Terminal,
) -> String {
    if matches!(kind, Some(ContextKind::Permission | ContextKind::Question)) {
        // Prefer a line ending with `?` or mentioning a tool/command
        if let Some(q) = tail_window
            .iter()
            .rev()
            .find(|l| l.ends_with('?') || l.contains("Do you want") || l.contains("Run "))
        {
            return truncate_chars(q, 96);
        }
    }
    if matches!(kind, Some(ContextKind::Error))
        && let Some(err) = tail_window.iter().rev().find(|l| {
            let lo = l.to_ascii_lowercase();
            lo.contains("error") || lo.contains("failed") || lo.contains("panic")
        })
    {
        return truncate_chars(err, 96);
    }
    if let Some(last) = tail_window.iter().rev().find(|l| l.len() > 8) {
        return truncate_chars(last, 96);
    }
    terminal.display_name()
}

fn build_quick_actions(
    state: AgentState,
    kind: Option<ContextKind>,
    tail_lower: &str,
) -> Vec<QuickAction> {
    let mut actions = Vec::new();
    match (state, kind) {
        (AgentState::Blocked, Some(ContextKind::Permission))
        | (_, Some(ContextKind::Permission)) => {
            if tail_lower.contains("[y/n]") || tail_lower.contains("(y/n)") {
                actions.push(QuickAction::Send {
                    label: "Yes (y)".into(),
                    text: "y".into(),
                    emphasis: ActionEmphasis::Primary,
                });
                actions.push(QuickAction::Send {
                    label: "No (n)".into(),
                    text: "n".into(),
                    emphasis: ActionEmphasis::Danger,
                });
            } else if tail_lower.contains("1.") && tail_lower.contains("2.") {
                actions.push(QuickAction::Keys {
                    label: "Approve (Enter)".into(),
                    keys: vec!["enter".into()],
                    emphasis: ActionEmphasis::Primary,
                });
                actions.push(QuickAction::Keys {
                    label: "Option 2".into(),
                    keys: vec!["2".into(), "enter".into()],
                    emphasis: ActionEmphasis::Secondary,
                });
                actions.push(QuickAction::Keys {
                    label: "Deny (Esc)".into(),
                    keys: vec!["esc".into()],
                    emphasis: ActionEmphasis::Danger,
                });
            } else {
                actions.push(QuickAction::Keys {
                    label: "Approve (Enter)".into(),
                    keys: vec!["enter".into()],
                    emphasis: ActionEmphasis::Primary,
                });
                actions.push(QuickAction::Keys {
                    label: "Cancel (Esc)".into(),
                    keys: vec!["esc".into()],
                    emphasis: ActionEmphasis::Danger,
                });
            }
        }
        (AgentState::Blocked, _) => {
            actions.push(QuickAction::Keys {
                label: "Confirm (Enter)".into(),
                keys: vec!["enter".into()],
                emphasis: ActionEmphasis::Primary,
            });
            actions.push(QuickAction::Keys {
                label: "Cancel (Esc)".into(),
                keys: vec!["esc".into()],
                emphasis: ActionEmphasis::Danger,
            });
        }
        (AgentState::DoneUnread, _) => {
            actions.push(QuickAction::MarkSeen {
                label: "Mark Seen".into(),
            });
        }
        (AgentState::Working, _) => {
            actions.push(QuickAction::Interrupt {
                label: "Stop".into(),
            });
        }
        _ => {}
    }
    actions
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Status;
    use std::collections::HashMap;

    fn sample_terminal(status: Option<Status>, turn: u64, seen: u64) -> Terminal {
        let mut labels = HashMap::new();
        if seen > 0 {
            labels.insert("herdr.seen".into(), seen.to_string());
        }
        Terminal {
            address: "t10".into(),
            argv: vec![],
            cols: 120,
            rows: 40,
            created_ms: 0,
            cwd: "D:\\proj".into(),
            exit_code: None,
            finished_ms: None,
            foreground: None,
            keep: true,
            labels,
            name: Some("API Agent".into()),
            notify: true,
            parent: None,
            pid: Some(1234),
            reason: None,
            records: HashMap::new(),
            reported: true,
            screen: "exact".into(),
            signal: None,
            state: "live".into(),
            status,
            status_ms: Some(100),
            template: None,
            title: "".into(),
            turn,
        }
    }

    #[test]
    fn extracts_claude_permission_prompt_and_actions() {
        let term = sample_terminal(
            Some(Status {
                state: "blocked".into(),
                app: "claude-code".into(),
                kind: Some("permission".into()),
                msg: "".into(),
                title: "".into(),
                progress: None,
            }),
            3,
            2,
        );
        let screen = "\x1b[33m╭──────────────────────────────────╮\x1b[0m\n\
                      │ Bash command                     │\n\
                      │   git push origin feature/auth   │\n\
                      │ Do you want to proceed?          │\n\
                      │ ❯ 1. Yes                         │\n\
                      │   2. Yes, and don't ask again    │\n\
                      │   3. No                          │\n\
                      ╰──────────────────────────────────╯\n\
                      ? for shortcuts";
        let ctx = extract_context(&term, screen, 999);
        assert_eq!(ctx.kind, Some(ContextKind::Permission));
        assert!(ctx.headline.contains("Do you want to proceed?"));
        assert!(ctx.quick_actions.iter().any(|a| matches!(
            a,
            QuickAction::Keys { label, .. } if label.contains("Approve")
        )));
    }

    #[test]
    fn extracts_unread_done_summary_and_mark_seen() {
        let term = sample_terminal(
            Some(Status {
                state: "done".into(),
                app: "claude-code".into(),
                kind: None,
                msg: "".into(),
                title: "".into(),
                progress: None,
            }),
            7,
            6,
        );
        let screen = "────────────────────────────────────\n\
                      Updated auth middleware and added 4 unit tests.\n\
                      All 28 cargo tests passed.\n\
                      ❯\n\
                      ? for shortcuts · shift+tab to cycle";
        let ctx = extract_context(&term, screen, 1000);
        assert_eq!(ctx.kind, Some(ContextKind::ReadySummary));
        assert!(ctx
            .snippet_lines
            .iter()
            .any(|l| l.contains("All 28 cargo tests passed.")));
        assert!(ctx
            .quick_actions
            .iter()
            .any(|a| matches!(a, QuickAction::MarkSeen { .. })));
    }
}
