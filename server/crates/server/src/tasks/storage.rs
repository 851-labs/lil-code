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
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

const MAX_TASKS: i64 = 64;

pub(crate) fn enabled(db: &Db) -> Result<Option<String>> {
    db.local("taskConfig", "generation")
}

/// Return a new generation only on a transition from disabled to enabled.
pub(super) fn configure(db: &Db, enable: bool) -> Result<Option<String>> {
    if !enable {
        db.conn.execute(
            "DELETE FROM private WHERE kind='taskConfig' AND id='generation'",
            [],
        )?;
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
    let count: i64 = db.conn.query_row(
        "SELECT count(*) FROM private WHERE kind='task'",
        [],
        |row| row.get(0),
    )?;
    if count >= MAX_TASKS {
        return Err(Error::invalid("At most 64 tasks per profile"));
    }
    Ok(())
}

pub(super) fn list(db: &Db) -> Result<Tasks> {
    let mut query = db
        .conn
        .prepare("SELECT body FROM private WHERE kind='task' ORDER BY id")?;
    let tasks = query
        .query_map([], |row| row.get::<_, String>(0))?
        .map(|body| Ok(serde_json::from_str::<StoredTask>(&body?)?.info))
        .collect::<Result<Vec<_>>>()?;
    Ok(Tasks {
        enabled: enabled(db)?.is_some(),
        tasks,
    })
}

pub(super) fn delete(db: &Db, id: &str) -> Result<()> {
    let removed = db.conn.execute(
        "DELETE FROM private WHERE kind IN ('task','taskDue') AND id=?",
        [id],
    )?;
    if removed == 0 {
        return Err(Error::missing());
    }
    Ok(())
}

pub(super) fn next_due_id(db: &Db, at: i64) -> Result<Option<String>> {
    let sql = "SELECT id FROM private WHERE kind='taskDue' AND CAST(body AS INTEGER)<=?
               ORDER BY CAST(body AS INTEGER), id LIMIT 1";
    Ok(db.conn.query_row(sql, [at], |row| row.get(0)).optional()?)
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
            db.conn.execute(
                "DELETE FROM private WHERE kind='taskDue' AND id=?",
                [&task.task_id],
            )?;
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
        insert(db, &run_key(&row.task_id), &run_id(row.run_number), &row)?;
        self.save(db)
    }
}

// The (kind, id) primary key prevents reusing a slot, event or run number.
// INSERT OR REPLACE would defeat that protection.
fn insert(db: &Db, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
    db.conn.execute(
        "INSERT INTO private VALUES(?,?,?)",
        params![kind, id, serde_json::to_string(value)?],
    )?;
    Ok(())
}

pub(super) fn reserve_slot(db: &Db, id: &str, due: u64, number: u64) -> Result<()> {
    insert(db, &format!("taskSlot:{id}"), &due.to_string(), &number)
}

pub(super) fn event_receipt(db: &Db, event: &TriggerTask) -> Result<Option<TaskReceipt>> {
    db.local(&format!("taskEvent:{}", event.task_id), &event.event_id)
}

pub(super) fn save_event(db: &Db, id: &str, receipt: &TaskReceipt) -> Result<()> {
    insert(db, &format!("taskEvent:{}", receipt.task_id), id, receipt)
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
    let mut stmt = db
        .conn
        .prepare("SELECT body FROM private WHERE kind=? AND id<? ORDER BY id DESC LIMIT ?")?;
    let mut rows = stmt.query(params![run_key(&query.task_id), before, limit as i64 + 1])?;
    let mut runs = Vec::<TaskRun>::new();
    while let Some(row) = rows.next()? {
        if runs.len() == limit {
            return Ok(TaskRuns {
                before: runs.last().map(|r| r.run_number),
                runs,
            });
        }
        let mut run = serde_json::from_str(&row.get::<_, String>(0)?)?;
        refresh_status(db, &mut run)?;
        runs.push(run);
    }
    Ok(TaskRuns { runs, before: None })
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
