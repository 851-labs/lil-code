//! Conversation lists need the current thread and its presentation state.
//! Never fetch turns, messages or credentials while building a list.

use crate::{Db, Error, Result, SqlResult};
use miso_protocol::{Access, Grant, Thread, ThreadsQuery};
use rusqlite::params;
use zeroize::Zeroizing;

const SUMMARIES: &str = "SELECT t.body, p.pinned IS 1, a.archived IS 1, c.path, n.name
    FROM thread t
    LEFT JOIN pin p ON p.id=t.id
    LEFT JOIN organization a ON a.id=t.id
    LEFT JOIN title n ON n.id=t.id
    LEFT JOIN thread_binding c ON c.thread_id=t.id AND t.writer=?1
    WHERE (?2 OR t.project_id IS ?3)
      AND (?4 IS NULL OR t.account_id=?4)
      AND (?5 OR a.archived IS NOT 1)";

impl Db {
    /// Return only this owner's in-flight threads, in signed version order.
    pub fn active_threads(&self) -> Result<Vec<Thread>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT body FROM thread WHERE writer=?
                 AND status IN ('running','waiting','stopping') ORDER BY stamp DESC,id",
            )
            .safe()?;
        let rows = stmt
            .query_map([self.id()], |r| r.get::<_, String>(0))
            .safe()?;
        rows.map(|row| Ok(serde_json::from_str(&Zeroizing::new(row.safe()?))?))
            .collect()
    }

    /// Fetch visible summaries in one statement, including pins, archives and
    /// eligible local paths. An account grant without a project only sees chats
    /// without a folder. SQLite's `IS` compares those two nulls as equal.
    pub fn thread_summaries(&self, grant: &Grant, query: &ThreadsQuery) -> Result<Vec<Thread>> {
        if !grant.allows("read") {
            return Err(Error::forbidden());
        }
        if let Some(id) = &query.project_id
            && !grant.permits(id)
        {
            return Ok(Vec::new());
        }
        let project = query.project_id.as_ref().or(grant.project_id.as_ref());
        let any_project = grant.unrestricted() && project.is_none();
        let owner = self.id();
        let mut stmt = self.conn.prepare_cached(SUMMARIES).safe()?;
        let mut rows = stmt
            .query(params![
                owner,
                any_project,
                project,
                grant.account_id,
                query.include_archived
            ])
            .safe()?;
        let mut results = Vec::new();
        while let Some(row) = rows.next().safe()? {
            let body: String = row.get(0).safe()?;
            let mut thread: Thread = serde_json::from_str(&Zeroizing::new(body))?;
            if !grant.permits_thread(thread.project_id.as_deref(), thread.account_id.as_deref()) {
                return Err(Error::forbidden());
            }
            thread.pinned = row.get(1).safe()?;
            thread.archived = row.get(2).safe()?;
            if let Some(title) = row.get(4).safe()? {
                thread.title = title;
            }
            thread.path = if thread.owner_id == owner
                && thread.project_id.is_some()
                && thread.access != Access::None
            {
                row.get(3).safe()?
            } else {
                None
            };
            results.push(thread);
        }
        // Equal timestamps are common after import. Give replicas the same
        // tie-breaker, independent of the order in which records arrived.
        results.sort_unstable_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.thread_id.cmp(&b.thread_id))
        });
        Ok(results)
    }
}

#[test]
fn summaries_search_the_thread_range_and_join_each_setting_by_key() {
    let key = "sqlite_autoindex_record_1";
    crate::assert_plan(
        SUMMARIES,
        &[key, key, key, key, "SEARCH c USING PRIMARY KEY"],
    );
}
