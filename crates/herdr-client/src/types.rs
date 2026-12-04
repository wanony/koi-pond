use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HelloResult {
    pub generation: u32,
    pub version: String,
    pub core: CoreInfo,
    pub framed: bool,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HolderInfo {
    pub pid: u32,
    pub instance: String,
    pub current: bool,
    pub terminals: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResult {
    pub core: CoreInfo,
    pub version: String,
    pub pid: u32,
    pub uptime_ms: u64,
    #[serde(default)]
    pub holders: Vec<HolderInfo>,
    pub live: usize,
    pub finished: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Foreground {
    pub pid: i32,
    pub name: String,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub cwd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Status {
    pub state: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub msg: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub progress: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirstMessage {
    pub sent: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub started: Option<bool>,
    #[serde(default)]
    pub turn: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Terminal {
    pub address: String,
    #[serde(default)]
    pub argv: Vec<String>,
    #[serde(default)]
    pub cols: u16,
    #[serde(default)]
    pub rows: u16,
    #[serde(default)]
    pub created_ms: u64,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub finished_ms: Option<u64>,
    #[serde(default)]
    pub foreground: Option<Foreground>,
    #[serde(default)]
    pub keep: bool,
    #[serde(default)]
    pub labels: HashMap<String, String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub notify: bool,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub records: HashMap<String, Status>,
    #[serde(default)]
    pub reported: bool,
    #[serde(default)]
    pub screen: String,
    #[serde(default)]
    pub signal: Option<i32>,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub status: Option<Status>,
    #[serde(default)]
    pub status_ms: Option<u64>,
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub turn: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AgentState {
    Blocked,
    Error,
    Working,
    DoneUnread,
    DoneRead,
    Idle,
    Shell,
    Finished,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Blocked => "Needs you",
            Self::Error => "Error",
            Self::Working => "Working",
            Self::DoneUnread => "Ready",
            Self::DoneRead => "Done",
            Self::Idle => "Waiting",
            Self::Shell => "Shell",
            Self::Finished => "Ended",
        }
    }

    pub fn needs_attention(self) -> bool {
        matches!(self, Self::Blocked | Self::Error)
    }

    pub fn is_ready_for_review(self) -> bool {
        matches!(self, Self::DoneUnread)
    }

    /// Lower rank sorts first in priority queues.
    pub fn priority_rank(self) -> u8 {
        match self {
            Self::Blocked => 0,
            Self::Error => 1,
            Self::DoneUnread => 2,
            Self::Working => 3,
            Self::DoneRead => 4,
            Self::Idle => 5,
            Self::Shell => 6,
            Self::Finished => 7,
        }
    }
}

impl Terminal {
    pub fn is_live(&self) -> bool {
        self.state == "live"
    }

    pub fn machine(&self) -> Option<&str> {
        self.address.split_once('/').map(|(m, _)| m)
    }

    pub fn seen_turn(&self) -> u64 {
        self.labels
            .get("herdr.seen")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0)
    }

    pub fn is_pinned(&self) -> bool {
        self.labels
            .get("herdr.pinned")
            .map(|v| !v.is_empty() && v != "0" && v != "false")
            .unwrap_or(false)
    }

    pub fn is_agent(&self) -> bool {
        if self.reported || self.status.is_some() || self.template.is_some() {
            return true;
        }
        if let Some(fg) = &self.foreground {
            let n = fg.name.to_ascii_lowercase();
            if n.contains("claude")
                || n.contains("codex")
                || n.contains("gemini")
                || n.contains("opencode")
                || n.contains("aider")
            {
                return true;
            }
        }
        false
    }

    pub fn app_name(&self) -> String {
        if let Some(st) = &self.status
            && !st.app.is_empty()
        {
            return st.app.clone();
        }
        if let Some(tpl) = &self.template
            && !tpl.is_empty()
        {
            return tpl.clone();
        }
        if let Some(fg) = &self.foreground
            && !fg.name.is_empty()
        {
            return fg.name.clone();
        }
        self.argv
            .first()
            .cloned()
            .unwrap_or_else(|| "terminal".to_string())
    }

    pub fn effective_state(&self) -> AgentState {
        if !self.is_live() {
            return AgentState::Finished;
        }
        if let Some(st) = &self.status {
            return match st.state.as_str() {
                "blocked" => AgentState::Blocked,
                "error" => AgentState::Error,
                "working" => AgentState::Working,
                "done" => {
                    if self.turn > self.seen_turn() {
                        AgentState::DoneUnread
                    } else {
                        AgentState::DoneRead
                    }
                }
                "idle" => AgentState::Idle,
                _ => AgentState::Idle,
            };
        }
        if self.is_agent() {
            AgentState::Idle
        } else {
            AgentState::Shell
        }
    }

    pub fn live_cwd(&self) -> &str {
        if let Some(fg) = &self.foreground
            && !fg.cwd.is_empty()
        {
            return fg.cwd.as_str();
        }
        self.cwd.as_str()
    }

    /// Friendly project label from `labels["where"]` prefix or folder basename.
    pub fn project_name(&self) -> String {
        if let Some(where_label) = self.labels.get("where")
            && let Some((proj, _)) = where_label.split_once(" / ")
            && !proj.trim().is_empty()
        {
            return proj.trim().to_string();
        }
        let cwd = self.live_cwd().trim_end_matches(['/', '\\']);
        cwd.rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("Workspace")
            .to_string()
    }

    /// Friendly session title from explicit name, `labels["where"]`, task label, or cleaned terminal title.
    pub fn display_name(&self) -> String {
        if let Some(name) = &self.name
            && !name.trim().is_empty()
        {
            return name.trim().to_string();
        }
        if let Some(where_label) = self.labels.get("where")
            && let Some((_, detail)) = where_label.split_once(" / ")
            && !detail.trim().is_empty()
        {
            return detail.trim().to_string();
        }
        if let Some(task) = self.labels.get("task")
            && !task.trim().is_empty()
        {
            return task.trim().to_string();
        }
        let cleaned = clean_title(&self.title);
        if !cleaned.is_empty() && !looks_like_path(&cleaned) {
            return cleaned;
        }
        format!("{} ({})", self.app_name(), self.address)
    }

    pub fn task_label(&self) -> Option<&str> {
        self.labels
            .get("task")
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
    }
}

fn clean_title(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '[' && c != '(' && c != '"')
        .trim()
        .to_string()
}

fn looks_like_path(s: &str) -> bool {
    s.starts_with('/')
        || s.starts_with("~/")
        || s.contains(":\\")
        || s.ends_with(".exe")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineView {
    pub name: String,
    pub target: String,
    pub id: String,
    pub host: String,
    pub version: String,
    pub state: String,
    #[serde(default)]
    pub via: bool,
    #[serde(default)]
    pub temporary: bool,
    #[serde(default)]
    pub since_ms: Option<u64>,
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListResult {
    pub terminals: Vec<Terminal>,
    #[serde(default)]
    pub hidden_finished: usize,
    #[serde(default)]
    pub machines: Vec<MachineView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineListResult {
    #[serde(default)]
    pub machines: Vec<MachineView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadResult {
    pub text: String,
    pub complete: bool,
    pub how: String,
    #[serde(default)]
    pub why: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendResult {
    pub turn: u64,
    #[serde(default)]
    pub started: Option<bool>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeysResult {
    pub turn: u64,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterruptResult {
    pub outcome: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecResult {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub timed_out: bool,
    pub ms: u64,
}

#[derive(Debug, Clone)]
pub struct DecodedExec {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReadResult {
    pub text: String,
    pub first: usize,
    pub last: usize,
    pub lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocGetResult {
    pub value: serde_json::Value,
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocSetResult {
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubscribeResult {
    #[serde(default)]
    pub channel: Option<u32>,
    pub seq: u64,
    #[serde(default)]
    pub terminals: Vec<Terminal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachResult {
    pub channel: u32,
    pub terminal: Terminal,
    #[serde(default)]
    pub resize_notifications: bool,
    #[serde(default)]
    pub automatic_input: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplateInfo {
    pub name: String,
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemplatesResult {
    #[serde(default)]
    pub templates: Vec<TemplateInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DisplaySpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fg: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<[u32; 2]>,
}
