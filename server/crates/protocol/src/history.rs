//! Non-destructive history operations. The returned thread owns new turn and
//! item IDs. Retained transcript items are for display, never provider input.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Resubmit a historical turn's prompt in a new thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RetryTurn {
    pub request_id: String,
    /// An idle thread on its execution owner.
    pub thread_id: String,
    /// Explicitly run this turn's original prompt in a new thread. Check
    /// for existing file changes first. If a command reply was lost, repeat
    /// that command with its original requestId to recover its receipt.
    pub turn_id: String,
    /// Reject a stale selection if the source has since advanced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_turn_id: Option<String>,
}

/// Create a new thread containing history through the selected turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ForkThread {
    pub request_id: String,
    /// An idle thread on its execution owner.
    pub thread_id: String,
    /// The selected turn must belong to that thread. Fork and rewind
    /// include it. Retry instead submits its original user prompt.
    pub turn_id: String,
    /// Reject a stale selection if the source has since advanced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_turn_id: Option<String>,
}

/// Archive the source and create a thread ending at the selected turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct RewindThread {
    pub request_id: String,
    /// An idle thread on its execution owner.
    pub thread_id: String,
    /// The selected turn must belong to that thread. Fork and rewind
    /// include it. Retry instead submits its original user prompt.
    pub turn_id: String,
    /// Reject a stale selection if the source has since advanced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_head_turn_id: Option<String>,
}

/// The operation that created a branch of conversational history.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum BranchKind {
    Retry,
    Fork,
    /// Archive the source and keep it readable, including its later turns.
    Rewind,
}

/// How the new thread initializes its provider session.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum ProviderContext {
    /// The first run starts a new native session without replaying history.
    Fresh,
}

/// Provenance of a thread produced by retry, fork or rewind.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct HistoryOrigin {
    pub operation: BranchKind,
    pub source_thread_id: String,
    pub source_turn_id: String,
    /// Number of turns copied into the new thread, excluding any live retry.
    pub inherited_turns: u64,
    /// Describes the first execution in the new thread.
    pub provider_context: ProviderContext,
    /// Always false. These operations never restore files or apply patches.
    pub files_restored: bool,
}

/// New thread and head turn created by a history operation.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct HistoryReceipt {
    /// ID of the new thread, in the same project and checkout.
    pub thread_id: String,
    /// For retry this is the newly submitted turn. For fork and rewind it is
    /// the copied head turn. Neither fork nor rewind dispatches a worker.
    pub turn_id: String,
    pub origin: HistoryOrigin,
}
