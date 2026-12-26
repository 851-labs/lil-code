//! Both directions of a subagent link refer to the same immutable row.

use crate::{Db, Error, Result, SqlResult};
use miso_protocol::{Receipt, Thread};
use rusqlite::params;

impl Db {
    /// Check whether a thread is reserved for a single delegated turn.
    pub fn is_subagent(&self, thread: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM delegation WHERE child_thread=?)",
                [thread],
                |r| r.get(0),
            )
            .safe()
    }

    /// Reserve the next child in launch order inside the admission transaction.
    pub fn attach_subagent(&self, parent: &Thread, child: &Thread, limit: usize) -> Result<bool> {
        let limit = i64::try_from(limit).map_err(|_| Error::internal())?;
        Ok(self
            .conn
            .execute(
                "INSERT INTO delegation(parent_thread,parent_turn,child_thread,child_turn,ordinal)
                 SELECT ?1,?2,?3,?4,count(*) FROM delegation
                 WHERE parent_turn=?2 HAVING count(*)<?5",
                params![
                    parent.thread_id,
                    parent.turn_id,
                    child.thread_id,
                    child.turn_id,
                    limit
                ],
            )
            .safe()?
            == 1)
    }

    /// Return the original child receipts in launch order, checking both parent IDs.
    pub fn subagents(&self, thread: &str, turn: &str) -> Result<Vec<Receipt>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT parent_thread,child_thread,child_turn FROM delegation
                 WHERE parent_turn=? ORDER BY ordinal",
            )
            .safe()?;
        let mut rows = stmt.query([turn]).safe()?;
        let mut children = Vec::new();
        while let Some(row) = rows.next().safe()? {
            if row.get::<_, String>(0).safe()? != thread {
                return Err(Error::missing());
            }
            children.push(Receipt {
                thread_id: row.get(1).safe()?,
                turn_id: row.get(2).safe()?,
            });
        }
        Ok(children)
    }
}
