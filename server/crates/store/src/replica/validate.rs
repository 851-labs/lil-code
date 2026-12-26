//! Verify typed bodies and the links between records after authentication.
//! An absent parent may be on a later page. For known parents, a child must
//! have the same writer. Snapshot queries enforce that relationship on reads.

use super::wire::{Ownership, Page, Record, valid_id};
use crate::kinds::wire as names;
use crate::{Db, Error, Result, SqlResult};
use miso_protocol::{Access, Entry, Location, Patch, Project, Thread, Turn, error::Kind};
use rusqlite::OptionalExtension;

/// Required application checks for record formats owned outside the store.
/// The signed JSON is passed unmodified. The store verifies signatures before
/// calling these functions and checks ownership and parent links itself.
pub struct Validators {
    /// Validate an account, credential or preference, including a tombstone.
    /// Credentials include the matching profile body if it is on this page.
    pub settings:
        fn(db: &Db, kind: &str, id: &str, body: &str, profile: Option<&str>) -> Result<()>,
    /// Verify attachment metadata, content identity and media limits.
    pub attachment: fn(id: &str, writer: &str, body: &str) -> Result<()>,
    /// Validate question fields, attachment references and other content.
    pub entry: fn(&Entry) -> Result<()>,
    /// Check sensitive paths and local aliases before import and export.
    pub safe_patch: fn(&Db, &Patch) -> Result<bool>,
}

fn invalid() -> Error {
    Error::invalid("Invalid replicated record")
}

impl Record {
    pub(super) fn validate(&self, db: &Db, page: &Page<'_>, rules: &Validators) -> Result<()> {
        match self.kind.as_str() {
            names::ATTACHMENT => (rules.attachment)(&self.id, &self.writer, &self.body),
            names::ACCOUNT | names::PREFERENCE => {
                let profile = self
                    .credential_for()
                    .and_then(|id| page.get(&(names::ACCOUNT, id)))
                    .map(|record| record.body.as_str());
                (rules.settings)(db, &self.kind, &self.id, &self.body, profile)
            }
            names::GROUPING => {
                if self.id != "sidebar" || !self.body.trim_start().starts_with('"') {
                    return Err(invalid());
                }
                self.parse::<miso_protocol::Grouping>().map(|_| ())
            }
            // Settings above have additional key rules.
            _ if self.body == "null" && self.ownership() == Ownership::AnyMember => Ok(()),
            names::PROJECT => {
                let project: Project = self.parse()?;
                if project.project_id != self.id
                    || project.name.trim().is_empty()
                    || project.name.len() > 200
                {
                    return Err(invalid());
                }
                Ok(())
            }
            names::PIN | names::ORGANIZATION => self.parse::<bool>().map(|_| ()),
            names::TITLE | names::SECTION => {
                let limit = if self.kind == names::TITLE { 200 } else { 120 };
                if !miso_protocol::valid_label(&self.parse::<String>()?, limit) {
                    return Err(invalid());
                }
                Ok(())
            }
            names::SECTION_ORDER | names::PIN_ORDER | names::MEMBER_ORDER => {
                self.parse::<i64>().map(|_| ())
            }
            names::SECTION_MEMBER => {
                if !valid_id(&self.parse::<String>()?) {
                    return Err(invalid());
                }
                Ok(())
            }
            names::THREAD => {
                let thread: Thread = self.parse()?;
                let valid_project = match &thread.project_id {
                    Some(id) => valid_id(id),
                    None => {
                        thread.access == Access::None
                            && matches!(thread.location, Location::Local)
                            && thread.base_commit.is_none()
                            && thread.imported.is_none()
                    }
                };
                if thread.path.is_some()
                    || !valid_project
                    || !valid_id(&thread.turn_id)
                    || !valid_id(&thread.agent)
                    || thread.account_id.as_deref().is_some_and(|id| !valid_id(id))
                {
                    return Err(invalid());
                }
                self.check_identity(&thread.owner_id, &thread.thread_id)?;
                self.check_thread_scope(db, &thread)
            }
            names::TURN => {
                let turn: Turn = self.parse()?;
                self.check_identity(&turn.owner_id, &turn.turn_id)?;
                self.check_parent(db, page, names::THREAD, &turn.thread_id)
            }
            names::ENTRY => {
                let entry: Entry = self.parse()?;
                (rules.entry)(&entry)?;
                self.check_identity(&entry.owner_id, &entry.entry_id)?;
                self.check_parents(db, page, &entry.thread_id, &entry.turn_id)
            }
            names::PATCH => {
                let patch: Patch = self.parse()?;
                self.check_identity(&patch.owner_id, &patch.turn_id)?;
                self.check_parents(db, page, &patch.thread_id, &patch.turn_id)
            }
            _ => Err(invalid()),
        }
    }

    // Changing the project would expose earlier messages to another grant.
    // A permission change within a thread must also keep its billing identity.
    fn check_thread_scope(&self, db: &Db, thread: &Thread) -> Result<()> {
        let current = match db.get(crate::kinds::THREAD, &self.id) {
            Ok(current) => current,
            Err(error) if error.kind == Kind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if current.project_id != thread.project_id
            || current.account_id != thread.account_id
            || current.agent != thread.agent
        {
            return Err(Error::forbidden());
        }
        Ok(())
    }

    fn check_identity(&self, owner: &str, id: &str) -> Result<()> {
        if self.writer != owner {
            return Err(Error::forbidden());
        }
        if self.id != id {
            return Err(invalid());
        }
        Ok(())
    }

    fn check_parents(&self, db: &Db, page: &Page<'_>, thread: &str, turn: &str) -> Result<()> {
        self.check_parent(db, page, names::THREAD, thread)?;
        self.check_parent(db, page, names::TURN, turn)
    }

    fn check_parent(&self, db: &Db, page: &Page<'_>, kind: &str, id: &str) -> Result<()> {
        if !valid_id(id) {
            return Err(invalid());
        }
        let mismatch = if let Some(parent) = page.get(&(kind, id)) {
            parent.writer != self.writer
        } else {
            let writer: Option<String> = db
                .conn
                .query_row(
                    "SELECT writer FROM record WHERE kind=? AND id=?",
                    [kind, id],
                    |row| row.get(0),
                )
                .optional()
                .safe()?;
            writer.is_some_and(|writer| writer != self.writer)
        };
        if mismatch {
            return Err(Error::forbidden());
        }
        Ok(())
    }
}

/// Resolve winners before counting positions and open calls. Otherwise a
/// completed call arriving after a new start could temporarily exceed a limit.
pub(super) fn history(db: &Db, winners: &[&Record]) -> Result<()> {
    use std::collections::BTreeMap;
    let mut turns = BTreeMap::<String, (Turn, i64)>::new();
    let mut changes = BTreeMap::<String, Vec<(Entry, i64)>>::new();
    for record in winners {
        match record.kind.as_str() {
            names::THREAD => {
                let thread: Thread = record.parse()?;
                if let Some(old) = db.find(crate::kinds::THREAD, &record.id)?
                    && thread.turn_id == old.turn_id
                    && !old.status.active()
                    && thread.status.active()
                {
                    return Err(invalid());
                }
                // Orphans on an earlier page must agree with a late parent.
                let mismatch: bool = db
                    .conn
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM entry WHERE thread_id=?1 AND writer!=?2)
                         OR EXISTS(SELECT 1 FROM turn WHERE thread_id=?1 AND writer!=?2)",
                        [&record.id, &record.writer],
                        |r| r.get(0),
                    )
                    .safe()?;
                if mismatch {
                    return Err(Error::forbidden());
                }
            }
            names::TURN => {
                let turn: Turn = record.parse()?;
                if turn.number == 0
                    || turn.number > i64::MAX as u64
                    || turn.status.active() == turn.finished_at.is_some()
                {
                    return Err(invalid());
                }
                if let Some(old) = db.find(crate::kinds::TURN, &record.id)?
                    && (old.thread_id != turn.thread_id
                        || old.number != turn.number
                        || old.started_at != turn.started_at
                        || old.access != turn.access
                        || !old.status.active())
                {
                    return Err(invalid());
                }
                changes.entry(record.id.clone()).or_default();
                turns.insert(record.id.clone(), (turn, record.stamp));
            }
            names::ENTRY => {
                let entry: Entry = record.parse()?;
                changes
                    .entry(entry.turn_id.clone())
                    .or_default()
                    .push((entry, record.stamp));
            }
            _ => {}
        }
    }
    for (id, updates) in changes {
        let parent = match turns.remove(&id) {
            Some(turn) => Some(turn),
            None => db
                .conn
                .query_row(
                    "SELECT body,stamp FROM record WHERE kind='turn' AND id=?",
                    [&id],
                    |r| Ok((crate::json_column::<Turn>(r, 0)?, r.get(1)?)),
                )
                .optional()
                .safe()?,
        };
        if let Some((turn, stamp)) = &parent
            && !turn.status.active()
        {
            let running: bool = db.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM record WHERE kind='entry' AND json_extract(body,'$.turnId')=?
                    AND json_extract(body,'$.state')='running' AND stamp>=?)",
                rusqlite::params![id, stamp], |r| r.get(0),
            ).safe()?;
            if running {
                return Err(invalid());
            }
            for (entry, version) in &updates {
                // Copies and imports can begin with a finished turn. Earlier
                // versions can also arrive late, but the writer cannot keep
                // revising entries once the turn is closed.
                if version >= stamp
                    && (crate::entries::running(entry)
                        || db.find(crate::kinds::ENTRY, &entry.entry_id)?.is_some())
                {
                    return Err(invalid());
                }
            }
        }
        let entries: Vec<_> = updates.iter().map(|(entry, _)| entry).collect();
        db.check_entries(&id, parent.as_ref().map(|(turn, _)| turn), &entries)?;
    }
    Ok(())
}
