//! Conversation lists need the current thread and its presentation state.
//! Never fetch turns, messages or credentials while building a list.

use crate::{Db, Error, Result, SqlResult};
use lil_code_protocol::{Access, Grant, Thread, ThreadsQuery};
use rusqlite::params;
use zeroize::Zeroizing;

impl Db {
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
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT t.body, json_extract(p.body,'$') IS 1, json_extract(a.body,'$') IS 1,
                        c.body, json_extract(n.body,'$')
                 FROM records AS t
                 LEFT JOIN records AS p ON p.kind='pin' AND p.id=t.id
                 LEFT JOIN records AS a ON a.kind='organization' AND a.id=t.id
                 LEFT JOIN records AS n ON n.kind='title' AND n.id=t.id
                 LEFT JOIN private AS c ON c.kind='checkout' AND c.id=t.id AND t.writer=?1
                 WHERE t.kind='thread' AND t.body!='null'
                   AND (?2 OR json_extract(t.body,'$.projectId') IS ?3)
                   AND (?4 IS NULL OR json_extract(t.body,'$.accountId')=?4)
                   AND (?5 OR json_extract(a.body,'$') IS NOT 1)",
            )
            .safe()?;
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
                let path: Option<String> = row.get(3).safe()?;
                path.map(|s| serde_json::from_str(&Zeroizing::new(s)))
                    .transpose()?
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
