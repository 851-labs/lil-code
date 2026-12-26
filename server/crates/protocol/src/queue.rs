//! Pending prompts stay on the execution owner until they become user messages.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Reserve a follow-up prompt while a turn is active.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueAdd {
    pub request_id: String,
    pub thread_id: String,
    /// Must still be running or waiting for approval.
    pub turn_id: String,
    /// Nonblank, at most 128 KiB of UTF-8.
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachment_ids: Vec<String>,
}

/// Identifier of a prompt reserved for later dispatch.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueReceipt {
    pub thread_id: String,
    /// Reserved turnId. It becomes a turn only when dispatched.
    pub queue_id: String,
}

/// Select the local queue for a thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueQuery {
    pub thread_id: String,
}

/// One pending prompt and its position in the queue.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueItem {
    pub queue_id: String,
    /// One-based position. The head is 1.
    pub position: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachment_ids: Vec<String>,
    pub prompt: String,
}

/// Revise or move an existing pending prompt.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueUpdate {
    pub request_id: String,
    pub thread_id: String,
    pub queue_id: String,
    /// Replace the prompt, move it, or both.
    pub prompt: Option<String>,
    /// Replace attached files. An empty list clears them.
    pub attachment_ids: Option<Vec<String>>,
    /// Final one-based position among currently pending items.
    #[schemars(range(min = 1, max = 32))]
    pub position: Option<usize>,
}

/// Remove a prompt before it starts running.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueRemove {
    pub request_id: String,
    pub thread_id: String,
    pub queue_id: String,
}

/// Resume a paused queue after verifying the last turn and current head.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueResume {
    pub request_id: String,
    pub thread_id: String,
    /// Most recent terminal turn. Resume starts the queued prompt only.
    /// If the first sign-in failed before a session opened, reconnect the
    /// account first. Resuming then opens a session for the queued prompt.
    pub turn_id: String,
    /// The currently displayed queue head.
    pub queue_id: String,
}

/// Send additional input to an existing running turn.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SteerTurn {
    pub request_id: String,
    pub thread_id: String,
    /// Target exactly this running turn. Never create another turn.
    pub turn_id: String,
    pub prompt: String,
}

/// Identifier for tracking a submitted steering request.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct SteerReceipt {
    pub thread_id: String,
    pub turn_id: String,
    /// Accepted for delivery. The corresponding user message appears only on acknowledgement.
    pub steer_id: String,
}

/// Delivery state of input sent to an active turn.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum SteerStatus {
    Pending,
    Sending,
    Applied,
    Rejected,
    Interrupted,
}

/// Latest delivery state of a steering request.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Steering {
    pub steer_id: String,
    pub turn_id: String,
    pub status: SteerStatus,
}

/// Pending prompts, pause reason and steering state for a thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct QueueView {
    pub thread_id: String,
    pub turn_id: String,
    pub items: Vec<QueueItem>,
    /// Present when automatic dispatch has stopped. Use queue.resume on the head.
    pub paused_reason: Option<String>,
    /// Most recent steering request. Interrupted means delivery is uncertain. Never replay automatically.
    pub steering: Option<Steering>,
}
