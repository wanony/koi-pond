//! Async client, state store, context enricher, and git/PR helpers over `herdr-core` (`hc connect`).

pub mod client;
pub mod enricher;
pub mod git;
pub mod protocol;
pub mod store;
pub mod summarizer;
pub mod types;

pub use client::{AttachHandle, ChannelPacket, CoreEvent, EventStream, HerdrClient};
pub use enricher::{ActionEmphasis, AgentContext, ContextKind, QuickAction, extract_context};
pub use git::{
    ChangedFile, PrListResult, PrLoadState, PrReviewState, PullRequest, RepoSummary,
    WorktreeEntry,
};
pub use store::{
    ConnectionState, ProjectGroup, StoreCommand, WorkspaceHandle, WorkspaceSnapshot,
    spawn_workspace_store,
};
pub use summarizer::{RollingSummarizer, SummaryUpdate};
pub use types::{AgentState, CoreInfo, DisplaySpec, MachineView, Status, Terminal};
