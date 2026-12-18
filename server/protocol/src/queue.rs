//! Pending prompts stay on the execution owner until they become user items.
use super::{Deserialize, JsonSchema, Serialize};

model!(QueueAdd {
    request_id: String,
    thread_id: String,
    /// Must still be running or waiting for approval.
    turn_id: String,
    /// Nonblank, at most 128 KiB of UTF-8.
    prompt: String,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    attachment_ids:Vec<String>
});
model!(QueueReceipt {
    thread_id: String,
    /// Reserved turnId. It becomes a turn only when dispatched.
    queue_id: String
});
model!(QueueQuery { thread_id: String });
model!(QueueItem {
    queue_id: String,
    /// One-based position. The head is 1.
    position: usize,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    attachment_ids:Vec<String>,
    prompt: String
});
model!(QueueUpdate {
    request_id: String,
    thread_id: String,
    queue_id: String,
    /// Replace the prompt, move it, or both.
    prompt: Option<String>,
    /// Replace attached files. An empty list clears them.
    attachment_ids:Option<Vec<String>>,
    /// Final one-based position among currently pending items.
    #[schemars(range(min=1,max=32))]
    position: Option<usize>
});
model!(QueueRemove {
    request_id: String,
    thread_id: String,
    queue_id: String
});
model!(QueueResume {
    request_id: String,
    thread_id: String,
    /// Most recent terminal turn. Resume never replays this turn.
    turn_id: String,
    /// The currently displayed queue head.
    queue_id: String
});
model!(SteerTurn {
    request_id: String,
    thread_id: String,
    /// Target exactly this running turn. Never create another turn.
    turn_id: String,
    prompt: String
});
model!(SteerReceipt {
    thread_id: String,
    turn_id: String,
    /// Accepted for delivery. The corresponding user item appears only on acknowledgement.
    steer_id: String
});
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum SteerStatus {
    Pending,
    Sending,
    Applied,
    Rejected,
    Interrupted,
}
model!(Steering {
    steer_id: String,
    turn_id: String,
    status: SteerStatus
});
model!(QueueView {
    thread_id: String,
    turn_id: String,
    items: Vec<QueueItem>,
    /// Present when automatic dispatch has stopped. Use queue.resume on the head.
    paused_reason: Option<String>,
    /// Most recent steering request. Interrupted means delivery is uncertain. Never replay automatically.
    steering: Option<Steering>
});
