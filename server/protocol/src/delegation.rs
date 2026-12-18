//! Explicit one-level delegation on the parent turn's device. A child uses
//! the same provider, model, account and checkout, always with read access.
use super::{Deserialize, JsonSchema, Serialize, Status};

model!(StartSubagent {
    request_id: String,
    parent_thread_id: String,
    /// The current, running turn. Each turn may start up to four children.
    parent_turn_id: String,
    /// Must explicitly match the parent's configured agent.
    agent: String,
    /// The only input to a fresh, single-turn session. No automatic replay.
    prompt: String
});
model!(ListSubagents {
    parent_thread_id: String,
    parent_turn_id: String
});
model!(WaitSubagents {
    parent_thread_id: String,
    parent_turn_id: String,
    /// Maximum wait for all children to finish. Defaults to 10000 ms.
    /// A timeout returns the current list with complete=false.
    #[schemars(range(min=1,max=30000))]
    timeout_ms: Option<u64>
});
model!(CancelSubagent {
    request_id: String,
    parent_thread_id: String,
    parent_turn_id: String,
    /// The exact child thread and turn returned by subagent.start.
    thread_id: String,
    turn_id: String
});
model!(SubagentOutcome {
    /// Open thread.read with this ID to see all items and any pending approval.
    thread_id: String,
    turn_id: String,
    status: Status,
    error: Option<String>,
    /// Terminal assistant text, up to 8192 UTF-8 bytes. Null while active.
    /// Incomplete turns may contain partial text. Always check status.
    result: Option<String>,
    truncated: bool
});
model!(Subagents {
    project_id: String,
    parent_thread_id: String,
    parent_turn_id: String,
    /// Maximum starts per parent turn, including finished children.
    limit: usize,
    /// True when none of the currently registered children are active.
    complete: bool,
    children: Vec<SubagentOutcome>
});
