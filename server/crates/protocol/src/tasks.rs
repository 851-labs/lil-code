//! Owner-controlled tasks on this profile. Only the resulting normal threads
//! replicate. A task cannot send data to a different execution device.

use crate::{Access, Status};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Enable or disable task dispatch on this profile.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ConfigureTasks {
    pub request_id: String,
    /// Persist opt-in on this device. Off by default.
    pub enabled: bool,
}

/// Bounded repetition policy for a scheduled task.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskRepeat {
    /// Fixed interval in elapsed seconds, independent of time zone.
    #[schemars(range(min = 60, max = 31536000))]
    pub interval_seconds: u64,
    /// Includes the first run and any blocked attempts. No unbounded repeats.
    #[schemars(range(min = 2, max = 1000))]
    pub max_runs: u64,
}

/// When a task may start a new thread.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[schemars(description = "")]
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

/// Define a task with explicit agent, prompt and trigger.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CreateTask {
    pub request_id: String,
    pub project_id: String,
    /// Always explicit. Shared agent and account defaults cannot change this task.
    pub agent: String,
    /// Providers require a named account with a portable key. Native login is excluded.
    pub account_id: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    #[serde(deserialize_with = "crate::input::name")]
    pub access: Access,
    pub prompt: String,
    #[serde(deserialize_with = "crate::input::trigger")]
    pub trigger: TaskTrigger,
    #[serde(default)]
    pub paused: bool,
}

/// Identifier of a local task definition.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskId {
    pub task_id: String,
}

/// Configuration and current dispatch state of a task.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskInfo {
    pub task_id: String,
    pub project_id: String,
    pub agent: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub access: Access,
    pub prompt: String,
    pub trigger: TaskTrigger,
    pub paused: bool,
    /// Null for events or a finished schedule.
    pub next_due_at: Option<u64>,
    pub run_count: u64,
}

/// Task definitions and profile-wide dispatch state.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Tasks {
    pub enabled: bool,
    pub tasks: Vec<TaskInfo>,
}

/// Pause or resume one task's future runs.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct PauseTask {
    pub request_id: String,
    pub task_id: String,
    pub paused: bool,
}

/// Remove a task definition while retaining its run history.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct DeleteTask {
    pub request_id: String,
    pub task_id: String,
}

/// Deliver a deduplicated event to a task.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TriggerTask {
    pub request_id: String,
    pub task_id: String,
    pub event_type: String,
    /// Stable producer ID. Reusing it for this task returns the original run.
    pub event_id: String,
}

/// Identifiers of the run and turn started by a task.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskReceipt {
    pub task_id: String,
    pub run_number: u64,
    pub thread_id: String,
    pub turn_id: String,
}

/// Recorded outcome of a dispatch attempt, including blocked launches.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskRun {
    pub task_id: String,
    pub run_number: u64,
    pub started_at: u64,
    pub event_id: Option<String>,
    pub due_at: Option<u64>,
    /// Null if the scheduled attempt was blocked before starting a turn.
    pub thread_id: Option<String>,
    pub turn_id: Option<String>,
    pub status: Status,
    pub error: Option<String>,
}

/// Select a page of a task's run history.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskRunsQuery {
    pub task_id: String,
    /// Exclusive run number. Omit to begin with the latest run.
    pub before: Option<u64>,
    #[schemars(range(min = 1, max = 100))]
    pub limit: Option<usize>,
}

/// Runs and a cursor for fetching earlier attempts.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TaskRuns {
    pub runs: Vec<TaskRun>,
    pub before: Option<u64>,
}

/// Stop a particular task run by its number.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CancelTask {
    pub request_id: String,
    pub task_id: String,
    pub run_number: u64,
}
