//! Local task scheduling and run history.

use super::{Method, Permission::Owner};
use crate::{
    Ack, CancelTask, ConfigureTasks, CreateTask, DeleteTask, Empty, PauseTask, TaskId, TaskReceipt,
    TaskRuns, TaskRunsQuery, Tasks, TriggerTask,
};
use serde_json::json;

pub const TASK_CANCEL: Method<CancelTask, Ack> = Method::mutation(
    "task.cancel",
    Owner,
    "Cancel the exact turn started by a task run",
    || json!({"requestId": "cancel", "taskId": "k1", "runNumber": 1}),
);

pub const TASK_CONFIGURE: Method<ConfigureTasks, Ack> = Method::mutation(
    "task.configure",
    Owner,
    "Enable or disable task dispatch on this profile",
    || json!({"requestId": "config", "enabled": false}),
);

pub const TASK_CREATE: Method<CreateTask, TaskId> = Method::mutation(
    "task.create",
    Owner,
    "Define a local scheduled or event task",
    || {
        json!({
            "requestId": "create",
            "projectId": "p1",
            "agent": "fake",
            "prompt": "Summarize",
            "trigger": {"kind": "schedule", "dueAt": 2_000_000_000_000_u64},
            "paused": true
        })
    },
);

pub const TASK_DELETE: Method<DeleteTask, Ack> = Method::mutation(
    "task.delete",
    Owner,
    "Delete a definition and retain its run history",
    || json!({"requestId": "delete", "taskId": "k1"}),
);

pub const TASK_LIST: Method<Empty, Tasks> = Method::query(
    "task.list",
    Owner,
    "Inspect profile opt-in and local task definitions",
    || json!({}),
);

pub const TASK_PAUSE: Method<PauseTask, Ack> = Method::mutation(
    "task.pause",
    Owner,
    "Pause or resume future dispatches",
    || json!({"requestId": "pause", "taskId": "k1", "paused": true}),
);

pub const TASK_RUNS: Method<TaskRunsQuery, TaskRuns> = Method::query(
    "task.runs",
    Owner,
    "Read recent run status, newest first",
    || json!({"taskId": "k1"}),
);

pub const TASK_TRIGGER: Method<TriggerTask, TaskReceipt> = Method::mutation(
    "task.trigger",
    Owner,
    "Send one named event to a local task",
    || {
        json!({
            "requestId": "event",
            "taskId": "k1",
            "eventType": "build.done",
            "eventId": "build-20"
        })
    },
);
