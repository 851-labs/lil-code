//! Owner-enabled tasks live in one encrypted profile. Only the resulting
//! threads replicate. Events use the API transaction. The scheduler opens
//! a transaction for each due slot.
mod dispatch;
mod scheduler;
mod storage;
#[cfg(test)]
mod tests;

use crate::{
    App, Change,
    commit::{Effect, Pending},
    db::Db,
    error::{Error, Result},
    now,
    threads::Scope,
};
use miso_protocol::{
    Ack, Cancel, CancelTask, ConfigureTasks, CreateTask, DeleteTask, PauseTask, TaskId, TaskInfo,
    TaskReceipt, TaskRuns, TaskRunsQuery, Tasks, TriggerTask,
};
use miso_store::kinds;
use serde::{Deserialize, Serialize};

pub(crate) use storage::enabled;

const TASK: kinds::Local<StoredTask> = kinds::Local::new(kinds::private::TASK);

#[derive(Serialize, Deserialize)]
pub(crate) struct StoredTask {
    info: TaskInfo,
    // Original directory identity. Project rebinding must never redirect a job.
    source: (u64, u64),
}

enum Occurrence {
    Event(String),
    Scheduled(u64),
}

fn require_enabled(db: &Db) -> Result<()> {
    enabled(db)?.ok_or(Error::conflict(
        "tasks_disabled",
        "Enable tasks explicitly on this profile first",
    ))?;
    Ok(())
}

pub(crate) fn configure(db: &Db, input: ConfigureTasks) -> Result<Pending<Ack>> {
    let result = Pending::new(Ack { ok: true }).notify(Change::Refresh);
    Ok(match storage::configure(db, input.enabled)? {
        Some(generation) => result.defer(Effect::Scheduler(generation)),
        None => result,
    })
}

pub(crate) fn create(db: &Db, input: CreateTask) -> Result<Pending<TaskId>> {
    require_enabled(db)?;
    storage::check_capacity(db)?;
    let task = StoredTask::new(db, input)?;
    task.save(db)?;
    Ok(Pending::new(TaskId {
        task_id: task.info.task_id,
    })
    .notify(Change::Refresh))
}

pub(crate) fn list(db: &Db) -> Result<Tasks> {
    storage::list(db)
}

pub(crate) fn pause(db: &Db, input: PauseTask) -> Result<Pending<Ack>> {
    let mut task = StoredTask::get(db, &input.task_id)?;
    task.info.paused = input.paused;
    task.save(db)?;
    Ok(Pending::new(Ack { ok: true }).notify(Change::Refresh))
}

pub(crate) fn delete(db: &Db, input: DeleteTask) -> Result<Pending<Ack>> {
    db.delete_task(&input.task_id)?;
    Ok(Pending::new(Ack { ok: true }).notify(Change::Refresh))
}

pub(crate) fn trigger(app: &App, db: &Db, input: TriggerTask) -> Result<Pending<TaskReceipt>> {
    let mut task = StoredTask::get(db, &input.task_id)?;
    task.check_event(&input)?;
    // Disabling or pausing stops new work. A committed event still has a receipt.
    if let Some(receipt) = storage::event_receipt(db, &input)? {
        return Ok(Pending::new(receipt));
    }
    require_enabled(db)?;
    let turn = task.prepare(app, db)?;
    let event = Occurrence::Event(input.event_id.clone());
    task.record(db, now(), event, Ok(&turn.receipt))?;
    let receipt = turn.receipt;
    let result = TaskReceipt {
        task_id: input.task_id,
        run_number: task.info.run_count,
        thread_id: receipt.thread_id,
        turn_id: receipt.turn_id,
    };
    storage::save_event(db, &input.event_id, &result)?;
    Ok(Pending::new(result).launch(turn.job))
}

pub(crate) fn cancel(scope: Scope<'_>, input: CancelTask) -> Result<Pending<Ack>> {
    let run = storage::run(scope.db, &input.task_id, input.run_number)?;
    let (Some(thread_id), Some(turn_id)) = (run.thread_id, run.turn_id) else {
        return Err(Error::conflict(
            "stale_turn",
            "This attempt did not start a turn",
        ));
    };
    scope.cancel(Cancel {
        request_id: input.request_id,
        thread_id,
        turn_id,
    })
}

pub(crate) fn runs(db: &Db, query: TaskRunsQuery) -> Result<TaskRuns> {
    storage::runs(db, query)
}
