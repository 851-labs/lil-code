//! Task records use the profile's encrypted private table. The caller owns
//! the transaction that covers the definition, occurrence and thread changes.
use super::{Occurrence, StoredTask};
use crate::{
    db::Db,
    error::{Error, Result},
    uid,
};
use lil_code_protocol::{
    Receipt, Status, TaskReceipt, TaskRun, TaskRuns, TaskRunsQuery, Tasks, TriggerTask, Turn,
};

const MAX_TASKS: i64 = 64;

pub(crate) fn enabled(db: &Db) -> Result<Option<String>> {
    db.local("taskConfig", "generation")
}

/// Return a new generation only on a transition from disabled to enabled.
pub(super) fn configure(db: &Db, enable: bool) -> Result<Option<String>> {
    if !enable {
        db.forget("taskConfig", "generation")?;
        return Ok(None);
    }
    if enabled(db)?.is_some() {
        return Ok(None);
    }
    let generation = uid();
    db.remember("taskConfig", "generation", &generation)?;
    Ok(Some(generation))
}

pub(super) fn check_capacity(db: &Db) -> Result<()> {
    if db.task_count()? >= MAX_TASKS {
        return Err(Error::invalid("At most 64 tasks per profile"));
    }
    Ok(())
}

pub(super) fn list(db: &Db) -> Result<Tasks> {
    let tasks = db
        .stored_tasks::<StoredTask>()?
        .into_iter()
        .map(|task| task.info)
        .collect();
    Ok(Tasks {
        enabled: enabled(db)?.is_some(),
        tasks,
    })
}

impl StoredTask {
    pub(super) fn get(db: &Db, id: &str) -> Result<Self> {
        db.local("task", id)?.ok_or_else(Error::missing)
    }

    pub(super) fn save(&self, db: &Db) -> Result<()> {
        let task = &self.info;
        db.remember("task", &task.task_id, self)?;
        // Idle ticks only scan due times, never the prompt text.
        if let Some(due) = task.next_due_at
            && !task.paused
        {
            db.remember("taskDue", &task.task_id, &due)?;
        } else {
            db.forget("taskDue", &task.task_id)?;
        }
        Ok(())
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
        db.insert_once(&run_key(&row.task_id), &run_id(row.run_number), &row)?;
        self.save(db)
    }
}

pub(super) fn reserve_slot(db: &Db, id: &str, due: u64, number: u64) -> Result<()> {
    db.insert_once(&format!("taskSlot:{id}"), &due.to_string(), &number)
}

pub(super) fn event_receipt(db: &Db, event: &TriggerTask) -> Result<Option<TaskReceipt>> {
    db.local(&format!("taskEvent:{}", event.task_id), &event.event_id)
}

pub(super) fn save_event(db: &Db, id: &str, receipt: &TaskReceipt) -> Result<()> {
    db.insert_once(&format!("taskEvent:{}", receipt.task_id), id, receipt)
}

fn run_key(task: &str) -> String {
    format!("taskRun:{task}")
}

// Run numbers are fixed-width text keys so SQLite orders them numerically.
fn run_id(number: u64) -> String {
    format!("{number:020}")
}

pub(super) fn run(db: &Db, task: &str, number: u64) -> Result<TaskRun> {
    db.local(&run_key(task), &run_id(number))?
        .ok_or_else(Error::missing)
}

pub(super) fn runs(db: &Db, query: TaskRunsQuery) -> Result<TaskRuns> {
    let limit = query.limit.unwrap_or(20);
    if !(1..=100).contains(&limit) {
        return Err(Error::invalid("Read 1 to 100 runs per page"));
    }
    let before = run_id(query.before.unwrap_or(u64::MAX));
    let mut page = db.task_run_page(&run_key(&query.task_id), &before, limit)?;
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
    let turn: Turn = db.get("turn", id)?;
    if turn.owner_id != db.id() || run.thread_id.as_ref() != Some(&turn.thread_id) {
        return Err(Error::internal());
    }
    run.status = turn.status;
    run.error = turn.error;
    Ok(())
}
