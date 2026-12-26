//! Scheduler state is local. The caller's transaction covers the definition,
//! run, unique occurrence and any thread created by the attempt.

use crate::{Db, Error, Result, SqlResult, json_column};
use miso_protocol::{Status, TaskInfo, TaskReceipt, TaskRun, TaskRuns};
use rusqlite::{OptionalExtension, Row, params};
use zeroize::Zeroizing;

impl Db {
    /// Count definitions without reading prompts or history.
    pub fn task_count(&self) -> Result<i64> {
        self.conn
            .query_row("SELECT count(*) FROM task", [], |row| row.get(0))
            .safe()
    }

    /// List current definitions in task ID order.
    pub fn stored_tasks(&self) -> Result<Vec<TaskInfo>> {
        let mut query = self
            .conn
            .prepare("SELECT info FROM task ORDER BY id")
            .safe()?;
        query
            .query_map([], |row| json_column(row, 0))
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    /// Load the definition and the directory identity pinned at creation.
    pub fn task(&self, id: &str) -> Result<(TaskInfo, (u64, u64))> {
        self.conn
            .query_row("SELECT info,source FROM task WHERE id=?", [id], |r| {
                Ok((json_column(r, 0)?, json_column(r, 1)?))
            })
            .optional()
            .safe()?
            .ok_or_else(Error::missing)
    }

    /// The index follows the definition's current schedule, including pauses.
    pub fn save_task(&self, task: &TaskInfo, source: (u64, u64)) -> Result<()> {
        let info = Zeroizing::new(serde_json::to_string(task)?);
        self.conn
            .execute(
                "INSERT OR REPLACE INTO task(id,info,source) VALUES(?,?,?)",
                params![task.task_id, info.as_str(), serde_json::to_string(&source)?],
            )
            .safe()?;
        Ok(())
    }

    /// Remove a definition and its due time while preserving run history.
    pub fn delete_task(&self, id: &str) -> Result<()> {
        if self
            .conn
            .execute("DELETE FROM task WHERE id=?", [id])
            .safe()?
            == 0
        {
            return Err(Error::missing());
        }
        Ok(())
    }

    /// Return the earliest active task due by the supplied timestamp.
    pub fn next_due_task(&self, at: i64) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT id FROM task WHERE paused=0 AND due_at<=? ORDER BY due_at,id LIMIT 1",
                [at],
                |r| r.get(0),
            )
            .optional()
            .safe()
    }

    /// Record one attempt and claim its scheduled time or event ID exactly once.
    pub fn insert_task_run(&self, run: &TaskRun) -> Result<()> {
        let integer = |n| i64::try_from(n).map_err(|_| Error::internal());
        let number = integer(run.run_number)?;
        self.conn
            .execute(
                "INSERT INTO task_run(task_id,number,started_at,thread_id,turn_id,error)
                 VALUES(?,?,?,?,?,?)",
                params![
                    run.task_id,
                    number,
                    integer(run.started_at)?,
                    run.thread_id,
                    run.turn_id,
                    run.error
                ],
            )
            .safe()?;
        match (&run.event_id, run.due_at) {
            (Some(event), None) if run.thread_id.is_some() => self.conn.execute(
                "INSERT INTO task_event(task_id,number,event_id) VALUES(?,?,?)",
                params![run.task_id, number, event],
            ),
            (None, Some(due)) => self.conn.execute(
                "INSERT INTO task_slot(task_id,number,due_at) VALUES(?,?,?)",
                params![run.task_id, number, integer(due)?],
            ),
            _ => return Err(Error::internal()),
        }
        .safe()?;
        Ok(())
    }

    /// Read the original receipt even after a pause or scheduler shutdown.
    pub fn task_event(&self, task: &str, event: &str) -> Result<Option<TaskReceipt>> {
        self.conn
            .query_row(
                "SELECT number,thread_id,turn_id FROM task_event
                 JOIN task_run USING(task_id,number) WHERE task_id=? AND event_id=?",
                [task, event],
                |r| {
                    Ok(TaskReceipt {
                        task_id: task.into(),
                        run_number: r.get::<_, i64>(0)? as u64,
                        thread_id: r.get(1)?,
                        turn_id: r.get(2)?,
                    })
                },
            )
            .optional()
            .safe()
    }

    /// Load the original attempt, regardless of subsequent turns in its thread.
    pub fn task_run(&self, task: &str, number: u64) -> Result<TaskRun> {
        let number = i64::try_from(number).map_err(|_| Error::missing())?;
        self.conn
            .query_row(
                "SELECT * FROM task_history WHERE task_id=? AND number=?",
                params![task, number],
                attempt,
            )
            .optional()
            .safe()?
            .ok_or_else(Error::missing)
    }

    /// Read a task’s run history newest first, excluding the cursor.
    pub fn task_run_page(&self, task: &str, before: u64, limit: usize) -> Result<TaskRuns> {
        let before = before.min(i64::MAX as u64) as i64;
        let mut stmt = self
            .conn
            .prepare(
                "SELECT * FROM task_history WHERE task_id=? AND number<?
                 ORDER BY number DESC LIMIT ?",
            )
            .safe()?;
        let mut rows = stmt
            .query(params![task, before, crate::fetch_limit(limit)?])
            .safe()?;
        let mut runs = Vec::<TaskRun>::new();
        while let Some(row) = rows.next().safe()? {
            if runs.len() == limit {
                return Ok(TaskRuns {
                    before: runs.last().map(|r| r.run_number),
                    runs,
                });
            }
            runs.push(attempt(row).safe()?);
        }
        Ok(TaskRuns { runs, before: None })
    }
}

// At dispatch a run either failed to launch or started the referenced turn.
// The runtime reads that turn's current status before returning a page.
fn attempt(row: &Row<'_>) -> rusqlite::Result<TaskRun> {
    let error: Option<String> = row.get("error")?;
    Ok(TaskRun {
        task_id: row.get("task_id")?,
        run_number: row.get::<_, i64>("number")? as u64,
        started_at: row.get::<_, i64>("started_at")? as u64,
        due_at: row.get::<_, Option<i64>>("due_at")?.map(|n| n as u64),
        event_id: row.get("event_id")?,
        thread_id: row.get("thread_id")?,
        turn_id: row.get("turn_id")?,
        status: if error.is_some() {
            Status::Failed
        } else {
            Status::Running
        },
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrences_require_runs_and_cannot_be_reused_after_deletion() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("profile"), "scheduler fixture").unwrap();
        let mut info: TaskInfo = serde_json::from_value(serde_json::json!({
            "taskId":"t", "projectId":"p", "agent":"fake", "access":"read", "prompt":"test",
            "trigger":{"kind":"schedule","dueAt":5}, "paused":true, "nextDueAt":5, "runCount":0
        }))
        .unwrap();
        db.save_task(&info, (1, 2)).unwrap();
        assert_eq!(db.next_due_task(5).unwrap(), None);
        info.paused = false;
        db.save_task(&info, (1, 2)).unwrap();
        assert_eq!(db.next_due_task(5).unwrap().as_deref(), Some("t"));

        assert!(
            db.conn
                .execute("INSERT INTO task_slot VALUES(?,?,?)", params!["t", 1, 5])
                .is_err()
        );
        assert!(
            db.conn
                .execute(
                    "INSERT INTO task_event VALUES(?,?,?)",
                    params!["t", 1, "event"]
                )
                .is_err()
        );
        let insert = |number, due| {
            let tx = db.transaction()?;
            db.insert_task_run(&TaskRun {
                task_id: "t".into(),
                run_number: number,
                started_at: due,
                due_at: Some(due),
                event_id: None,
                thread_id: None,
                turn_id: None,
                status: Status::Failed,
                error: Some("busy".into()),
            })?;
            tx.commit()
        };
        insert(1, 5).unwrap();
        insert(2, 10).unwrap();
        db.delete_task("t").unwrap();
        assert_eq!(db.next_due_task(10).unwrap(), None);
        assert!(insert(3, 5).is_err());
        assert!(insert(2, 15).is_err());
        let page = db.task_run_page("t", u64::MAX, 1).unwrap();
        assert_eq!(page.before, Some(2));
        assert_eq!(page.runs[0].due_at, Some(10));
        let last = db.task_run_page("t", 2, 1).unwrap();
        assert_eq!(last.before, None);
        assert_eq!(last.runs[0].due_at, Some(5));
    }
}
