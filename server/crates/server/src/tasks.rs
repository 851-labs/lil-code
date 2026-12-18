//! Owner-enabled tasks live in one encrypted profile. Only the resulting
//! threads replicate. Events use the API transaction. The scheduler opens
//! a transaction for each due slot.
mod dispatch;
mod scheduler;
mod storage;
#[cfg(test)]
mod tests;

use crate::{
    Change,
    api::{Call, Effect},
    db::Db,
    error::{Error, Result},
    threads::now,
};
use lil_code_protocol::{
    Ack, Cancel, CancelTask, ConfigureTasks, CreateTask, DeleteTask, Empty, PauseTask, Receipt,
    TaskId, TaskInfo, TaskReceipt, TaskRuns, TaskRunsQuery, Tasks, TriggerTask,
};
use serde::{Deserialize, Serialize};

pub(crate) use storage::enabled;

#[derive(Serialize, Deserialize)]
struct StoredTask {
    info: TaskInfo,
    // Original directory identity. Project rebinding must never redirect a job.
    source: (u64, u64),
}

/// A thread written within the current transaction. Publish only after commit.
struct PreparedRun {
    receipt: Receipt,
    effect: Effect,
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

impl Call<'_> {
    pub(crate) fn configure_tasks(&mut self, input: ConfigureTasks) -> Result<Ack> {
        if let Some(generation) = storage::configure(self.db, input.enabled)? {
            self.effect = Some(Effect::Scheduler(generation));
        }
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }

    pub(crate) fn create_task(&mut self, input: CreateTask) -> Result<TaskId> {
        require_enabled(self.db)?;
        storage::check_capacity(self.db)?;
        let task = StoredTask::new(self.db, input)?;
        task.save(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(TaskId {
            task_id: task.info.task_id,
        })
    }

    pub(crate) fn list_tasks(&self, _: Empty) -> Result<Tasks> {
        storage::list(self.db)
    }

    pub(crate) fn pause_task(&mut self, input: PauseTask) -> Result<Ack> {
        let mut task = StoredTask::get(self.db, &input.task_id)?;
        task.info.paused = input.paused;
        task.save(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }

    pub(crate) fn delete_task(&mut self, input: DeleteTask) -> Result<Ack> {
        storage::delete(self.db, &input.task_id)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }

    pub(crate) fn trigger_task(&mut self, input: TriggerTask) -> Result<TaskReceipt> {
        let mut task = StoredTask::get(self.db, &input.task_id)?;
        task.check_event(&input)?;
        // Disabling or pausing stops new work. A committed event still has a receipt.
        if let Some(receipt) = storage::event_receipt(self.db, &input)? {
            return Ok(receipt);
        }
        require_enabled(self.db)?;
        let PreparedRun { receipt, effect } = task.prepare(self.app, self.db)?;
        let event = Occurrence::Event(input.event_id.clone());
        task.record(self.db, now(), event, Ok(&receipt))?;
        let result = TaskReceipt {
            task_id: input.task_id,
            run_number: task.info.run_count,
            thread_id: receipt.thread_id,
            turn_id: receipt.turn_id,
        };
        storage::save_event(self.db, &input.event_id, &result)?;
        self.effect = Some(effect);
        self.changed = Some(Change::Project(task.info.project_id));
        Ok(result)
    }

    pub(crate) fn cancel_task(&mut self, input: CancelTask) -> Result<Ack> {
        let run = storage::run(self.db, &input.task_id, input.run_number)?;
        let (Some(thread_id), Some(turn_id)) = (run.thread_id, run.turn_id) else {
            return Err(Error::conflict(
                "stale_turn",
                "This attempt did not start a turn",
            ));
        };
        self.cancel(Cancel {
            request_id: input.request_id,
            thread_id,
            turn_id,
        })
    }

    pub(crate) fn task_runs(&self, query: TaskRunsQuery) -> Result<TaskRuns> {
        storage::runs(self.db, query)
    }
}
