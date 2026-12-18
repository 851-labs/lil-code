//! Non-destructive history operations. The returned thread owns new turn and
//! item IDs. Retained transcript items are for display, never provider input.
use super::{Deserialize, JsonSchema, Serialize};

macro_rules! branch_request {
    ($name:ident) => {
        model!($name {
            request_id: String,
            /// An idle thread on its execution owner.
            thread_id: String,
            /// The selected turn must belong to that thread. Fork and rewind
            /// include it. Retry instead submits its original user prompt.
            turn_id: String,
            /// Reject a stale selection if the source has since advanced.
            #[serde(default,skip_serializing_if="Option::is_none")]
            expected_head_turn_id: Option<String>
        });
    };
}
branch_request!(RetryTurn);
branch_request!(ForkThread);
branch_request!(RewindThread);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum BranchKind {
    Retry,
    Fork,
    /// Archive the source and keep it readable, including its later turns.
    Rewind,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum ProviderContext {
    /// The first run starts a new native session without replaying history.
    Fresh,
}

model!(HistoryOrigin {
    operation: BranchKind,
    source_thread_id: String,
    source_turn_id: String,
    /// Number of turns copied into the new thread, excluding any live retry.
    inherited_turns: u64,
    /// Describes the first execution in the new thread.
    provider_context: ProviderContext,
    /// Always false. These operations never restore files or apply patches.
    files_restored: bool
});
model!(HistoryReceipt {
    /// ID of the new thread, in the same project and checkout.
    thread_id: String,
    /// For retry this is the newly submitted turn. For fork and rewind it is
    /// the copied head turn. Neither fork nor rewind dispatches a worker.
    turn_id: String,
    origin: HistoryOrigin
});
