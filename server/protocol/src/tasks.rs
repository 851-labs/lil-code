//! Owner-controlled tasks on this profile. Only the resulting normal threads
//! replicate. A task cannot send data to a different execution device.
use super::{Access, Deserialize, JsonSchema, Serialize, Status};

model!(ConfigureTasks {
    request_id: String,
    /// Persist opt-in on this device. Off by default.
    enabled: bool
});
model!(TaskRepeat {
    /// Fixed interval in elapsed seconds, independent of time zone.
    #[schemars(range(min = 60, max = 31536000))]
    interval_seconds: u64,
    /// Includes the first run and any blocked attempts. No unbounded repeats.
    #[schemars(range(min = 2, max = 1000))]
    max_runs: u64
});

#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum TaskTrigger {
    Schedule {
        /// Unix milliseconds. A late scheduler attempts only the latest due slot.
        due_at: u64,
        /// Omit for a one-shot run.
        repeat: Option<TaskRepeat>,
    },
    Event {
        /// Literal event name accepted by task.trigger. No prompt interpolation.
        event_type: String,
    },
}

model!(CreateTask {
    request_id: String,
    project_id: String,
    /// Always explicit. Shared agent and account defaults cannot change this task.
    agent: String,
    /// Providers require a named account with a portable key. Native login is excluded.
    account_id: Option<String>,
    model: Option<String>,
    #[serde(default)]
    access: Access,
    prompt: String,
    trigger: TaskTrigger,
    #[serde(default)]
    paused: bool
});
model!(TaskId { task_id: String });
model!(TaskInfo {
    task_id: String,
    project_id: String,
    agent: String,
    account_id: Option<String>,
    model: Option<String>,
    access: Access,
    prompt: String,
    trigger: TaskTrigger,
    paused: bool,
    /// Null for events or a finished schedule.
    next_due_at: Option<u64>,
    run_count: u64
});
model!(Tasks { enabled: bool, tasks: Vec<TaskInfo> });
model!(PauseTask {
    request_id: String,
    task_id: String,
    paused: bool
});
model!(DeleteTask {
    request_id: String,
    task_id: String
});
model!(TriggerTask {
    request_id: String,
    task_id: String,
    event_type: String,
    /// Stable producer ID. Reusing it for this task returns the original run.
    event_id: String
});
model!(TaskReceipt {
    task_id: String,
    run_number: u64,
    thread_id: String,
    turn_id: String
});
model!(TaskRun {
    task_id: String,
    run_number: u64,
    started_at: u64,
    event_id: Option<String>,
    due_at: Option<u64>,
    /// Null if the scheduled attempt was blocked before starting a turn.
    thread_id: Option<String>,
    turn_id: Option<String>,
    status: Status,
    error: Option<String>
});
model!(TaskRunsQuery {
    task_id: String,
    /// Exclusive run number. Omit to begin with the latest run.
    before: Option<u64>,
    #[schemars(range(min=1,max=100))]
    limit: Option<usize>
});
model!(TaskRuns { runs: Vec<TaskRun>, before: Option<u64> });
model!(CancelTask {
    request_id: String,
    task_id: String,
    run_number: u64
});
