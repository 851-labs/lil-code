//! Local task indexes. The scheduler can find the next due ID without
//! deserializing a command, and run history survives task deletion.

use crate::{
    Db, Error, Result, SqlResult,
    kinds::{self, Local},
};
use miso_protocol::{TaskRun, TaskRuns};
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;

impl Db {
    /// Count local task definitions without reading their contents.
    pub fn task_count(&self) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT count(*) FROM private WHERE kind=?",
                [kinds::private::TASK],
                |row| row.get(0),
            )
            .safe()
    }

    /// Decode the local task definitions in task ID order.
    pub fn stored_tasks<T: DeserializeOwned>(&self, key: Local<T>) -> Result<Vec<T>> {
        let mut query = self
            .conn
            .prepare("SELECT body FROM private WHERE kind=? ORDER BY id")
            .safe()?;
        let rows = query
            .query_map([key.name()], |row| row.get::<_, String>(0))
            .safe()?;
        rows.map(|body| Ok(serde_json::from_str(&body.safe()?)?))
            .collect()
    }

    /// Remove a definition and its due time while preserving run history.
    pub fn delete_task(&self, id: &str) -> Result<()> {
        let removed = self
            .conn
            .execute(
                "DELETE FROM private WHERE kind IN (?,?) AND id=?",
                [kinds::private::TASK, kinds::TASK_DUE.name(), id],
            )
            .safe()?;
        if removed == 0 {
            return Err(Error::missing());
        }
        Ok(())
    }

    /// Return the earliest task due by the supplied timestamp.
    pub fn next_due_task(&self, at: i64) -> Result<Option<String>> {
        let sql = "SELECT id FROM private WHERE kind=? AND CAST(body AS INTEGER)<=?
                   ORDER BY CAST(body AS INTEGER), id LIMIT 1";
        self.conn
            .query_row(sql, params![kinds::TASK_DUE.name(), at], |row| row.get(0))
            .optional()
            .safe()
    }

    /// Read a task’s run history newest first, excluding the cursor.
    pub fn task_run_page(
        &self,
        key: Local<TaskRun>,
        before: &str,
        limit: usize,
    ) -> Result<TaskRuns> {
        let mut stmt = self
            .conn
            .prepare("SELECT body FROM private WHERE kind=? AND id<? ORDER BY id DESC LIMIT ?")
            .safe()?;
        let mut rows = stmt
            .query(params![key.name(), before, crate::fetch_limit(limit)?])
            .safe()?;
        let mut runs = Vec::<TaskRun>::new();
        while let Some(row) = rows.next().safe()? {
            if runs.len() == limit {
                return Ok(TaskRuns {
                    before: runs.last().map(|r| r.run_number),
                    runs,
                });
            }
            runs.push(serde_json::from_str(&row.get::<_, String>(0).safe()?)?);
        }
        Ok(TaskRuns { runs, before: None })
    }
}
