//! Verify typed bodies and the links between records after authentication.
//! An absent parent may be on a later page. For known parents, a child must
//! have the same writer. Snapshot queries enforce that relationship on reads.

use super::wire::{Ownership, Record, Writers, valid_id};
use crate::{
    db::Db,
    error::{Error, Result},
    threads::interaction::History,
};
use lil_code_protocol::{Item, Patch, Project, Thread, Turn};
use rusqlite::OptionalExtension;

fn invalid() -> Error {
    Error::invalid("Invalid replicated record")
}

impl Record {
    pub(super) fn validate(&self, db: &Db, writers: &Writers<'_>) -> Result<()> {
        match self.kind.as_str() {
            "attachment" => {
                crate::threads::attachments::validate_record(&self.id, &self.writer, &self.body)
            }
            "account" | "preference" => {
                crate::accounts::validate_record(&self.kind, &self.id, &self.body)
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
                self.check_parent(db, writers, "thread", &turn.thread_id)
            }
            "item" => {
                let item: Item = self.parse()?;
                crate::threads::attachments::validate_item(&item)?;
                self.check_identity(&item.owner_id, &item.item_id)?;
                self.check_parents(db, writers, &item.thread_id, &item.turn_id)
            }
            "interaction" => {
                let history: History = self.parse()?;
                history.validate()?;
                self.check_identity(&history.owner_id, &history.turn_id)?;
                self.check_parents(db, writers, &history.thread_id, &history.turn_id)
            }
            "patch" => {
                let patch: Patch = self.parse()?;
                self.check_identity(&patch.owner_id, &patch.turn_id)?;
                self.check_parents(db, writers, &patch.thread_id, &patch.turn_id)
            }
            _ => Err(invalid()),
        }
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

    fn check_parents(
        &self,
        db: &Db,
        writers: &Writers<'_>,
        thread: &str,
        turn: &str,
    ) -> Result<()> {
        self.check_parent(db, writers, "thread", thread)?;
        self.check_parent(db, writers, "turn", turn)
    }

    fn check_parent(&self, db: &Db, writers: &Writers<'_>, kind: &str, id: &str) -> Result<()> {
        if !valid_id(id) {
            return Err(invalid());
        }
        let mismatch = if let Some(&writer) = writers.get(&(kind, id)) {
            writer != self.writer
        } else {
            let writer: Option<String> = db
                .conn
                .query_row(
                    "SELECT writer FROM records WHERE kind=? AND id=?",
                    [kind, id],
                    |row| row.get(0),
                )
                .optional()?;
            writer.is_some_and(|writer| writer != self.writer)
        };
        if mismatch {
            return Err(Error::forbidden());
        }
        Ok(())
    }
}
