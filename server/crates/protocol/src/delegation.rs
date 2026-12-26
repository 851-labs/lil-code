//! Explicit one-level delegation on the parent turn's device. A child uses
//! the same provider, model, account and checkout, always with read access.

use crate::Status;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Ask a running parent turn to start one read-only child.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct StartSubagent {
    pub request_id: String,
    pub parent_thread_id: String,
    /// The current, running turn. Each turn may start up to four children.
    pub parent_turn_id: String,
    /// Must explicitly match the parent's configured agent.
    pub agent: String,
    /// The only input to a fresh, single-turn session. No automatic replay.
    pub prompt: String,
}

/// Select the children of a particular parent turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ListSubagents {
    pub parent_thread_id: String,
    pub parent_turn_id: String,
}

/// Wait for a parent turn's children to finish or a timeout to elapse.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct WaitSubagents {
    pub parent_thread_id: String,
    pub parent_turn_id: String,
    /// Maximum wait for all children to finish. Defaults to 10000 ms.
    /// A timeout returns the current list with complete=false.
    #[schemars(range(min = 1, max = 30000))]
    pub timeout_ms: Option<u64>,
}

/// Stop one identified child of a parent turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CancelSubagent {
    pub request_id: String,
    pub parent_thread_id: String,
    pub parent_turn_id: String,
    /// The exact child thread and turn returned by subagent.start.
    pub thread_id: String,
    pub turn_id: String,
}

/// Current state and bounded result preview for a child.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SubagentOutcome {
    /// Open thread.read with this ID to see all entries and any pending approval.
    pub thread_id: String,
    pub turn_id: String,
    pub status: Status,
    pub error: Option<String>,
    /// Terminal assistant text, up to 8192 UTF-8 bytes. Null while active.
    /// Incomplete turns may contain partial text. Always check status.
    pub result: Option<String>,
    pub truncated: bool,
}

/// Children registered for one turn and their completion state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Subagents {
    pub project_id: Option<String>,
    pub parent_thread_id: String,
    pub parent_turn_id: String,
    /// Maximum starts per parent turn, including finished children.
    pub limit: usize,
    /// True when none of the currently registered children are active.
    pub complete: bool,
    pub children: Vec<SubagentOutcome>,
}
