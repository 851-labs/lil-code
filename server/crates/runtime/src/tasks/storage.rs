//! Task records use the profile's local tables. The caller owns
//! the transaction that covers the definition, occurrence and thread changes.
use super::{Occurrence, StoredTask};
use crate::{
    db::Db,
    error::{Error, Result},
    uid,
};
use miso_protocol::{Receipt, Status, TaskRun, TaskRuns, TaskRunsQuery, Tasks, Turn};
use miso_store::kinds;

const MAX_TASKS: i64 = 64;

pub(crate) fn enabled(db: &Db) -> Result<Option<String>> {
    db.local(kinds::TASK_CONFIG, "generation")
}

/// Return a new generation only on a transition from disabled to enabled.
pub(super) fn configure(db: &Db, enable: bool) -> Result<Option<String>> {
    if !enable {
        db.forget(kinds::TASK_CONFIG, "generation")?;
        return Ok(None);
    }
    if enabled(db)?.is_some() {
        return Ok(None);
    }
    let generation = uid();
    db.remember(kinds::TASK_CONFIG, "generation", &generation)?;
    Ok(Some(generation))
}

pub(super) fn check_capacity(db: &Db) -> Result<()> {
    if db.task_count()? >= MAX_TASKS {
        return Err(Error::invalid("At most 64 tasks per profile"));
    }
    Ok(())
}

pub(super) fn list(db: &Db) -> Result<Tasks> {
    let tasks = db.stored_tasks()?;
    Ok(Tasks {
        enabled: enabled(db)?.is_some(),
        tasks,
    })
}

impl StoredTask {
    pub(super) fn get(db: &Db, id: &str) -> Result<Self> {
        let (info, source) = db.task(id)?;
        Ok(Self { info, source })
    }

    pub(super) fn save(&self, db: &Db) -> Result<()> {
        db.save_task(&self.info, self.source)
    }

    pub(super) fn record(
        &mut self,
        db: &Db,
        started_at: u64,
        occurrence: Occurrence,
        outcome: std::result::Result<&Receipt, &Error>,
    ) -> Result<()> {
        let task = &mut self.info;
        task.run_count += 1;
        let (event_id, due_at) = match occurrence {
            Occurrence::Event(id) => (Some(id), None),
            Occurrence::Scheduled(due) => (None, Some(due)),
        };
        let row = TaskRun {
            task_id: task.task_id.clone(),
            run_number: task.run_count,
            started_at,
            due_at,
            event_id,
            thread_id: outcome.ok().map(|receipt| receipt.thread_id.clone()),
            turn_id: outcome.ok().map(|receipt| receipt.turn_id.clone()),
            status: if outcome.is_ok() {
                Status::Running
            } else {
                Status::Failed
            },
            error: outcome.err().map(|err| err.code.into()),
        };
        db.insert_task_run(&row)?;
        self.save(db)
    }
}

pub(super) fn runs(db: &Db, query: TaskRunsQuery) -> Result<TaskRuns> {
    let limit = query.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(Error::invalid("Read 1 to 100 runs per page"));
    }
    let mut page = db.task_run_page(&query.task_id, query.before.unwrap_or(u64::MAX), limit)?;
    for run in &mut page.runs {
        refresh_status(db, run)?;
    }
    Ok(page)
}

// Cancellation and startup recovery update the original turn. A later turn
// in that same thread must not change the historical outcome.
fn refresh_status(db: &Db, run: &mut TaskRun) -> Result<()> {
    let Some(id) = &run.turn_id else {
        return Ok(());
    };
    let turn: Turn = db.get(kinds::TURN, id)?;
    if turn.owner_id != db.id() || run.thread_id.as_ref() != Some(&turn.thread_id) {
        return Err(Error::internal());
    }
    run.status = turn.status;
    run.error = turn.error;
    Ok(())
}
