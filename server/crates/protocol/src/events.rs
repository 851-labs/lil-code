//! Consistent reads and the changes after their cursors.

use crate::{
    Account, Agent, Approval, Entry, MessagePhase, ProjectView, Question, Sidebar, TextDelta,
    Thread, Turn,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Maximum frames retained or sent in a single commit.
pub const MAX_CHANGES: usize = 8192;

/// Maximum bytes of JSON in a complete group of changes.
pub const MAX_CHANGE_BYTES: usize = 16 * 1024 * 1024;

/// The visible workspace, including archived conversations.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Workspace {
    /// Opaque position to follow with /v1/events?after=.
    pub cursor: String,
    pub projects: Vec<ProjectView>,
    /// Empty for a filtered reader.
    pub accounts: Vec<Account>,
    pub agents: Vec<Agent>,
    pub threads: Vec<Thread>,
    /// Shared layout is unavailable to a filtered reader.
    pub sidebar: Option<Sidebar>,
}

/// A single frame. Apply all frames through the one with an SSE id together.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct ChangeEvent {
    /// Resume after this cursor only once the complete group has been applied.
    pub cursor: String,
    #[serde(flatten)]
    pub change: Change,
}

/// One change to a workspace or conversation. Replace whole values by ID
/// except for text, which appends at a UTF-8 byte offset.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Change {
    /// The first piece creates an assistant message at this position.
    Text {
        #[serde(flatten)]
        delta: TextDelta,
        owner_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<MessagePhase>,
    },
    /// Insert or replace by entryId, ordered by turn number and position.
    Entry { entry: Entry },
    /// A conversation summary with this device's path and presentation flags.
    Thread { thread: Box<Thread> },
    /// Insert or replace by turnId.
    Turn { turn: Turn },
    /// Null clears the pending approval for this turn.
    Approval {
        thread_id: String,
        turn_id: String,
        approval: Option<Approval>,
    },
    /// Null clears the pending question for this turn.
    Question {
        thread_id: String,
        turn_id: String,
        question: Option<Question>,
    },
    /// A project with its binding on this device.
    /// Remove all changed and deleted projects in the batch first, then
    /// insert in the order received at these zero-based positions.
    Project {
        project: ProjectView,
        position: usize,
    },
    /// Public account metadata.
    Account { account: Account },
    /// Complete shared layout.
    Sidebar { sidebar: Sidebar },
    /// Discard the named value and any history below it.
    Removed { kind: RemovedKind, id: String },
}

impl Change {
    /// SSE event name and JSON type tag.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Text { .. } => "text",
            Self::Entry { .. } => "entry",
            Self::Thread { .. } => "thread",
            Self::Turn { .. } => "turn",
            Self::Approval { .. } => "approval",
            Self::Question { .. } => "question",
            Self::Project { .. } => "project",
            Self::Account { .. } => "account",
            Self::Sidebar { .. } => "sidebar",
            Self::Removed { .. } => "removed",
        }
    }
}

/// The ID namespace of a removal.
#[derive(Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum RemovedKind {
    Project,
    Account,
    Thread,
    Turn,
    Entry,
}

/// The cursor cannot be continued. Discard partial groups and read again.
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Reset {
    /// No other events follow on this connection.
    Reset,
}
