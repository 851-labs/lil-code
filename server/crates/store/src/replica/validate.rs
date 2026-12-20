//! Verify typed bodies and the links between records after authentication.
//! An absent parent may be on a later page. For known parents, a child must
//! have the same writer. Snapshot queries enforce that relationship on reads.

use super::wire::{Ownership, Page, Record, valid_id};
use crate::{Db, Error, Result, SqlResult};
use lil_code_protocol::{Item, Patch, Project, Thread, Turn};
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
    /// Validate the attachment references on an item.
    pub item: fn(&Item) -> Result<()>,
    /// Validate interaction history and return its untrusted identifiers.
    pub interaction: fn(body: &str) -> Result<InteractionLinks>,
    /// Check sensitive paths and local aliases before import and export.
    pub safe_patch: fn(&Db, &Patch) -> Result<bool>,
}

/// Identifiers extracted from an interaction after validating its event history.
pub struct InteractionLinks {
    /// Claimed writer, checked against the signing key.
    pub owner_id: String,
    /// Claimed parent thread.
    pub thread_id: String,
    /// Claimed parent turn and record ID.
    pub turn_id: String,
}

fn invalid() -> Error {
    Error::invalid("Invalid replicated record")
}

impl Record {
    pub(super) fn validate(&self, db: &Db, page: &Page<'_>, rules: &Validators) -> Result<()> {
        match self.kind.as_str() {
            "attachment" => (rules.attachment)(&self.id, &self.writer, &self.body),
            "account" | "preference" => {
                let profile = self
                    .credential_for()
                    .and_then(|id| page.get(&("account", id)))
                    .map(|record| record.body.as_str());
                (rules.settings)(db, &self.kind, &self.id, &self.body, profile)
            }
            // Account and preference tombstones above have additional key rules.
            _ if self.body == "null" && self.ownership() == Ownership::AnyMember => Ok(()),
            "project" => {
                let project: Project = self.parse()?;
                if project.project_id != self.id
                    || project.name.trim().is_empty()
                    || project.name.len() > 200
                {
                    return Err(invalid());
                }
                Ok(())
            }
            "pin" | "organization" => self.parse::<bool>().map(|_| ()),
            "thread" => {
                let thread: Thread = self.parse()?;
                if thread.path.is_some()
                    || !valid_id(&thread.project_id)
                    || !valid_id(&thread.turn_id)
                {
                    return Err(invalid());
                }
                self.check_identity(&thread.owner_id, &thread.thread_id)
            }
            "turn" => {
                let turn: Turn = self.parse()?;
                self.check_identity(&turn.owner_id, &turn.turn_id)?;
                self.check_parent(db, page, "thread", &turn.thread_id)
            }
            "item" => {
                let item: Item = self.parse()?;
                (rules.item)(&item)?;
                self.check_identity(&item.owner_id, &item.item_id)?;
                self.check_parents(db, page, &item.thread_id, &item.turn_id)
            }
            "interaction" => {
                let history = (rules.interaction)(&self.body)?;
                self.check_identity(&history.owner_id, &history.turn_id)?;
                self.check_parents(db, page, &history.thread_id, &history.turn_id)
            }
            "patch" => {
                let patch: Patch = self.parse()?;
                self.check_identity(&patch.owner_id, &patch.turn_id)?;
                self.check_parents(db, page, &patch.thread_id, &patch.turn_id)
            }
            _ => Err(invalid()),
        }
    }

    // Changing the project would expose earlier messages to another grant.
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
        self.check_parent(db, page, "thread", thread)?;
        self.check_parent(db, page, "turn", turn)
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
                    "SELECT writer FROM records WHERE kind=? AND id=?",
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
