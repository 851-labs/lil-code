//! Track keys, never signed bodies or credentials. The observer projects
//! current values once, after a successful commit under the profile lock.

use crate::{
    Db, Result, SqlResult, entries,
    kinds::{self, wire},
};
use miso_protocol::{Entry, RemovedKind};
use std::collections::BTreeSet;

/// A synchronous observer installed for the lifetime of the runtime.
pub trait Observer: Send + Sync {
    /// Invalidate cached grants before changing access. A reread must wait
    /// for the transaction to release the profile lock, even on rollback.
    fn revoking(&self);
    /// Called after the receipt and all rows have committed together.
    fn committed(&self, db: &Db, writes: Writes);
}

/// A record pruned by a membership change, with its former visibility.
pub struct Removal {
    /// Type of the deleted record.
    pub kind: RemovedKind,
    /// Identity from the signed record.
    pub id: String,
    /// Project of the former conversation.
    pub project: Option<String>,
    /// Account of the former conversation.
    pub account: Option<String>,
}

/// Distinct public values affected by one transaction.
#[derive(Default)]
pub struct Writes {
    /// Projects and their local bindings.
    pub projects: BTreeSet<String>,
    /// Profiles including changes to their credential status.
    pub accounts: BTreeSet<String>,
    /// Summaries including presentation or path changes.
    pub threads: BTreeSet<String>,
    /// Turn IDs.
    pub turns: BTreeSet<String>,
    /// Entry IDs.
    pub entries: BTreeSet<String>,
    /// Turn IDs whose approval changed.
    pub approvals: BTreeSet<String>,
    /// Turn IDs whose question changed.
    pub questions: BTreeSet<String>,
    /// Grouping, pins or section contents changed.
    pub sidebar: bool,
    /// History removed by roster reconciliation.
    pub removed: Vec<Removal>,
}

impl Writes {
    pub(crate) fn record(&mut self, kind: &str, id: &str) {
        match kind {
            wire::PROJECT => {
                self.projects.insert(id.into());
            }
            wire::ACCOUNT => {
                self.accounts
                    .insert(id.strip_prefix("credential:").unwrap_or(id).into());
            }
            wire::THREAD | wire::TITLE | wire::ORGANIZATION | wire::PIN => {
                self.threads.insert(id.into());
                self.sidebar |= matches!(kind, wire::ORGANIZATION | wire::PIN);
            }
            wire::TURN => {
                self.turns.insert(id.into());
            }
            wire::ENTRY => {
                self.entries.insert(id.into());
            }
            wire::GROUPING
            | wire::SECTION
            | wire::SECTION_MEMBER
            | wire::SECTION_ORDER
            | wire::PIN_ORDER
            | wire::MEMBER_ORDER => self.sidebar = true,
            _ => {}
        }
    }
}

impl Db {
    /// Install before handing the connection to workers.
    pub fn observe_commits(&mut self, observer: std::sync::Arc<dyn Observer>) {
        self.observer = Some(observer);
    }

    pub(crate) fn changed(&self, update: impl FnOnce(&mut Writes)) {
        if let Some(observer) = &self.observer {
            if self.conn.is_autocommit() {
                let mut writes = Writes::default();
                update(&mut writes);
                observer.committed(self, writes);
            } else {
                update(&mut self.writes.borrow_mut());
            }
        }
    }

    pub(crate) fn prompt_changed(&self, kind: &str, id: &str) {
        self.changed(|writes| {
            if kind == kinds::QUESTION.name() {
                writes.questions.insert(id.into());
            } else if kind == kinds::APPROVAL.name() {
                writes.approvals.insert(id.into());
            }
        });
    }

    /// A checkpoint catches storage up with already published live text.
    /// Later corrections to this entry still count as new writes.
    pub fn checkpointed(&self, entry_id: &str) {
        self.writes.borrow_mut().entries.remove(entry_id);
    }

    /// Load an entry as it appears in history on a peer that may have
    /// received a turn's final status ahead of its last tool update.
    pub fn visible_entry(&self, id: &str) -> Result<Option<Entry>> {
        let Some(mut entry) = self.find(kinds::ENTRY, id)? else {
            return Ok(None);
        };
        let Some(turn) = self.find(kinds::TURN, &entry.turn_id)? else {
            return Ok(None);
        };
        if entry.owner_id != turn.owner_id || entry.thread_id != turn.thread_id {
            return Ok(None);
        }
        if !turn.status.active() {
            entries::close(&mut entry);
        }
        Ok(Some(entry))
    }

    // Orphans can precede parents by many pages. When the parent arrives,
    // publish the descendants that have just become visible as well.
    pub(crate) fn received(&self, kind: &str, id: &str, new: bool) -> Result<()> {
        if self.observer.is_none() {
            return Ok(());
        }
        self.changed(|writes| writes.record(kind, id));
        match kind {
            wire::THREAD if new => {
                let mut writes = self.writes.borrow_mut();
                writes.sidebar |= self
                    .conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM pin WHERE id=?1 AND pinned IS 1)
                     OR EXISTS(SELECT 1 FROM section_member WHERE id=?1)",
                        [id],
                        |row| row.get::<_, bool>(0),
                    )
                    .safe()?;
                self.collect_ids(
                    "SELECT id FROM turn WHERE thread_id=?",
                    id,
                    &mut writes.turns,
                )?;
                self.collect_ids(
                    "SELECT id FROM entry WHERE thread_id=?",
                    id,
                    &mut writes.entries,
                )?;
            }
            wire::TURN => {
                let sql = if new {
                    "SELECT id FROM entry WHERE turn_id=?"
                } else {
                    "SELECT id FROM entry WHERE turn_id=?1 AND json_extract(body,'$.state')='running'
                     AND EXISTS(SELECT 1 FROM turn WHERE id=?1 AND status NOT IN ('running','waiting','stopping'))"
                };
                self.collect_ids(sql, id, &mut self.writes.borrow_mut().entries)?;
            }
            wire::ATTACHMENT => self.attachment_changed(id)?,
            _ => {}
        }
        Ok(())
    }

    fn collect_ids(&self, sql: &str, id: &str, out: &mut BTreeSet<String>) -> Result<()> {
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        for row in stmt.query_map([id], |row| row.get(0)).safe()? {
            out.insert(row.safe()?);
        }
        Ok(())
    }

    fn attachment_changed(&self, id: &str) -> Result<()> {
        self.collect_ids(
            "SELECT e.id FROM entry e CROSS JOIN json_each(e.body,'$.attachments') f
             WHERE json_extract(f.value,'$.attachmentId')=?",
            id,
            &mut self.writes.borrow_mut().entries,
        )
    }

    pub(crate) fn pruning(&self, kind: &str, id: &str) -> Result<()> {
        if self.observer.is_none() {
            return Ok(());
        }
        let (removed, thread_id) = match kind {
            wire::THREAD => {
                self.writes.borrow_mut().sidebar = true;
                (RemovedKind::Thread, id.into())
            }
            wire::TURN => (RemovedKind::Turn, self.get(kinds::TURN, id)?.thread_id),
            wire::ENTRY => {
                let Some(entry) = self.visible_entry(id)? else {
                    return Ok(());
                };
                (RemovedKind::Entry, entry.thread_id)
            }
            wire::ATTACHMENT => return self.attachment_changed(id),
            _ => {
                self.changed(|writes| writes.record(kind, id));
                return Ok(());
            }
        };
        if let Some(thread) = self.find(kinds::THREAD, &thread_id)? {
            self.writes.borrow_mut().removed.push(Removal {
                kind: removed,
                id: id.into(),
                project: thread.project_id,
                account: thread.account_id,
            });
        }
        Ok(())
    }
}
