//! Local task indexes. The scheduler can find the next due ID without
//! deserializing a command, and run history survives task deletion.

use super::Db;
use crate::{
    error::{Error, Result},
    tasks::StoredTask,
};
use lil_code_protocol::{TaskRun, TaskRuns};
use rusqlite::{OptionalExtension, params};

impl Db {
    pub(crate) fn task_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT count(*) FROM private WHERE kind='task'",
            [],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn stored_tasks(&self) -> Result<Vec<StoredTask>> {
        let mut query = self
            .conn
            .prepare("SELECT body FROM private WHERE kind='task' ORDER BY id")?;
        let rows = query.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|body| Ok(serde_json::from_str(&body?)?)).collect()
    }

    pub(crate) fn delete_task(&self, id: &str) -> Result<()> {
        let removed = self.conn.execute(
            "DELETE FROM private WHERE kind IN ('task','taskDue') AND id=?",
            [id],
        )?;
        if removed == 0 {
            return Err(Error::missing());
        }
        Ok(())
    }

    pub(crate) fn next_due_task(&self, at: i64) -> Result<Option<String>> {
        let sql = "SELECT id FROM private WHERE kind='taskDue' AND CAST(body AS INTEGER)<=?
                   ORDER BY CAST(body AS INTEGER), id LIMIT 1";
        Ok(self
            .conn
            .query_row(sql, [at], |row| row.get(0))
            .optional()?)
    }

    pub(crate) fn task_run_page(&self, kind: &str, before: &str, limit: usize) -> Result<TaskRuns> {
        let mut stmt = self
            .conn
            .prepare("SELECT body FROM private WHERE kind=? AND id<? ORDER BY id DESC LIMIT ?")?;
        let mut rows = stmt.query(params![kind, before, limit as i64 + 1])?;
        let mut runs = Vec::<TaskRun>::new();
        while let Some(row) = rows.next()? {
            if runs.len() == limit {
                return Ok(TaskRuns {
                    before: runs.last().map(|r| r.run_number),
                    runs,
                });
            }
            runs.push(serde_json::from_str(&row.get::<_, String>(0)?)?);
        }
        Ok(TaskRuns { runs, before: None })
    }
}
