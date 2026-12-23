//! Thread creation, follow-up turns and paged conversation history.

use crate::{Approval, AttachmentRef, HistoryOrigin, ImportOrigin, ListSubagents};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a thread runs relative to its registered project.
#[derive(Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Location {
    #[default]
    Local,
    NewWorktree {
        base: String,
    },
}

/// Project access granted to an agent, independent of its account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Access {
    // No project files, commands or checkout tools, even with a project selected.
    #[default]
    None,
    // Inspect files in the selected trusted project. No edits or commands.
    Read,
    // Read files and ask for a separate approval for each edit or command.
    Edit,
}

/// Execution state of a turn or its thread.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum Status {
    Running,
    Waiting,
    Stopping,
    Completed,
    Failed,
    Cancelled,
    Interrupted,
}

impl Status {
    /// Whether this turn still occupies its thread.
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Waiting | Self::Stopping)
    }
}

/// Reasoning level requested from a supporting agent.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
#[schemars(description = "")]
pub enum ReasoningEffort {
    None,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl ReasoningEffort {
    /// Return the spelling used on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

/// Create a thread and submit its first prompt in a single request.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct StartThread {
    /// Reuse only when retrying the same input against the same profile.
    pub request_id: String,
    /// Omit for a conversation without a folder. A project alone grants no access.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Local by default. A new worktree starts at the selected Git commit.
    #[serde(default)]
    #[serde(deserialize_with = "crate::input::location")]
    pub location: Location,
    /// Optional when selecting an account. Must match that account's agent.
    pub agent: Option<String>,
    /// Reuse one named account across projects. Its authentication method is fixed.
    pub account_id: Option<String>,
    /// OpenCode requires an advertised openai/ model.
    pub model: Option<String>,
    /// Optional Codex or Claude reasoning effort from agent.inspect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "crate::input::optional_name")]
    pub effort: Option<ReasoningEffort>,
    /// Defaults to none. Read and edit require an explicitly selected project.
    #[serde(default)]
    #[serde(deserialize_with = "crate::input::name")]
    pub access: Access,
    /// Nonblank, at most 128 KiB of UTF-8.
    pub prompt: String,
    /// Up to four distinct uploads from this project. Images require Codex.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 4))]
    pub attachment_ids: Vec<String>,
}

/// Submit a follow-up prompt to an existing thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct StartTurn {
    pub request_id: String,
    pub thread_id: String,
    /// Omit to keep the thread's permission. Changes take effect at this idle boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(deserialize_with = "crate::input::present_name")]
    #[schemars(with = "Access")]
    pub access: Option<Access>,
    /// Send the last seen turn ID to prevent a stale composer from changing access.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_turn_id: Option<String>,
    pub prompt: String,
    /// Up to four distinct uploads from this project. Images require Codex.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 4))]
    pub attachment_ids: Vec<String>,
}

/// Thread and turn identifiers returned when a prompt is accepted.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Receipt {
    pub thread_id: String,
    pub turn_id: String,
}

/// Stop the specified turn only if it is still the active turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Cancel {
    pub request_id: String,
    pub thread_id: String,
    pub turn_id: String,
}

/// Select threads by project and archive visibility.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ThreadsQuery {
    pub project_id: Option<String>,
    #[serde(default)]
    pub include_archived: bool,
}

/// Select a page of turns in a conversation.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ThreadQuery {
    pub thread_id: String,
    /// Omit for the most recent turns. Use the returned before value to go back.
    pub before: Option<u64>,
    /// 1 to 100 complete turns. Defaults to 20. Pages are also byte-limited.
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Organize a conversation without changing its owner or execution state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ThreadUpdate {
    pub request_id: String,
    pub thread_id: String,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    /// A single line of up to 200 UTF-8 bytes, without surrounding whitespace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 200))]
    pub title: Option<String>,
    /// Use alone with an unfiltered organizer grant. Omit beforeThreadId to append.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<crate::Placement>,
}

/// Conversation metadata, execution owner and latest turn state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Thread {
    pub thread_id: String,
    /// Null for a conversation without a folder. Fixed for the life of the thread.
    pub project_id: Option<String>,
    /// Only this device may run, cancel or answer approvals on this thread.
    pub owner_id: String,
    pub title: String,
    pub agent: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    /// Optional Codex or Claude reasoning effort from agent.inspect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReasoningEffort>,
    pub location: Location,
    pub base_commit: Option<String>,
    pub access: Access,
    pub turn_id: String,
    pub status: Status,
    pub updated_at: u64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    /// Parent turn of a single-turn child. Authority stays on the owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ListSubagents>,
    /// Present only on a non-destructive fork, rewind or retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<HistoryOrigin>,
    /// Present only for imported, read-only history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported: Option<ImportOrigin>,
    /// Null on a replica or without project access.
    pub path: Option<String>,
}

/// One numbered execution of a prompt within a thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Turn {
    pub thread_id: String,
    pub owner_id: String,
    pub turn_id: String,
    pub number: u64,
    /// Effective permission for this turn, even if a later turn changes it.
    pub access: Access,
    pub status: Status,
    /// Safe failure code. For reauth_required, reconnect the account. For
    /// rate_limited, wait before retrying. For usage_limit, check the account
    /// limit and reset time. For model_unavailable, choose a supported model
    /// in a new thread. For timeout, resume_unavailable or an interrupted
    /// turn, inspect the saved messages and changes before using turn.retry.
    /// An interrupted turn can have a partial reply and no error code.
    pub error: Option<String>,
}

/// A single ordered transcript entry.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Item {
    pub thread_id: String,
    pub owner_id: String,
    pub turn_id: String,
    pub item_id: String,
    pub position: u64,
    pub role: String,
    pub text: String,
    /// User input only. Fetch the bytes separately with attachment.read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(length(max = 4))]
    pub attachments: Vec<AttachmentRef>,
}

/// Conversation summaries matching a thread query.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Threads {
    pub threads: Vec<Thread>,
}

/// A page of conversation history and the current pending approvals.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Snapshot {
    /// Local record sequence. Not a cursor for replaying events.
    pub seq: i64,
    pub thread: Thread,
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    pub pending: Vec<Approval>,
    /// Exclusive turn number for the next page. Null ends pagination.
    pub before: Option<u64>,
}
