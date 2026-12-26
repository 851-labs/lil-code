//! Turn changed keys into the same public views as the snapshot reads.

use super::{Audience, Batch};
use crate::{Result, accounts, db::Db, threads};
use miso_protocol::{Change, EntryContent, RemovedKind, Thread};
use miso_store::{Writes, kinds};
use std::collections::BTreeSet;

impl Batch {
    pub(super) fn project(&mut self, db: &Db, mut writes: Writes) -> Result<()> {
        for removed in writes.removed {
            self.push(
                Audience::Thread(removed.project, removed.account),
                Change::Removed {
                    kind: removed.kind,
                    id: removed.id,
                },
            )?;
        }
        self.projects(db, writes.projects)?;
        for id in writes.accounts {
            let change = match accounts::visible_account(db, &id)? {
                Some(account) => Change::Account { account },
                None => Change::Removed {
                    kind: RemovedKind::Account,
                    id,
                },
            };
            self.push(Audience::Shared, change)?;
        }
        for id in writes.threads {
            if let Some(thread) = db.find(kinds::THREAD, &id)? {
                self.push(
                    Audience::thread(&thread),
                    Change::Thread {
                        thread: Box::new(threads::view(db, thread)?),
                    },
                )?;
            }
        }
        for id in writes.turns {
            let Some(turn) = db.find(kinds::TURN, &id)? else {
                continue;
            };
            if let Some(thread) = db.find(kinds::THREAD, &turn.thread_id)?
                && thread.owner_id == turn.owner_id
            {
                self.push(Audience::thread(&thread), Change::Turn { turn })?;
            }
        }
        for id in writes.entries {
            self.entry(db, &id, &mut writes.questions)?;
        }
        for id in writes.questions {
            let turn = db.get(kinds::TURN, &id)?;
            let thread = db.get(kinds::THREAD, &turn.thread_id)?;
            self.question(db, &thread)?;
        }
        for id in writes.approvals {
            let turn = db.get(kinds::TURN, &id)?;
            let thread = db.get(kinds::THREAD, &turn.thread_id)?;
            self.push(
                Audience::thread(&thread),
                Change::Approval {
                    approval: threads::pending(db, &thread)?,
                    thread_id: thread.thread_id,
                    turn_id: id,
                },
            )?;
        }
        if writes.sidebar {
            self.push(
                Audience::Shared,
                Change::Sidebar {
                    sidebar: db.sidebar()?,
                },
            )?;
        }
        Ok(())
    }

    fn projects(&mut self, db: &Db, mut ids: BTreeSet<String>) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        // A peer's signed version may put a changed project anywhere in the list.
        let projects = db.project_views(&crate::api::owner_grant())?;
        for (position, project) in projects.into_iter().enumerate() {
            if !ids.remove(&project.project_id) {
                continue;
            }
            let id = project.project_id.clone();
            let audience = if position == 0 {
                Audience::Project(id)
            } else {
                // A filtered grant sees at most one project. Its position
                // must not reveal how many other projects exist.
                self.push(
                    Audience::FilteredProject(id),
                    Change::Project {
                        project: project.clone(),
                        position: 0,
                    },
                )?;
                Audience::Shared
            };
            self.push(audience, Change::Project { project, position })?;
        }
        for id in ids {
            self.push(
                Audience::Project(id.clone()),
                Change::Removed {
                    kind: RemovedKind::Project,
                    id,
                },
            )?;
        }
        Ok(())
    }

    fn entry(&mut self, db: &Db, id: &str, questions: &mut BTreeSet<String>) -> Result<()> {
        let Some(mut entry) = db.visible_entry(id)? else {
            return Ok(());
        };
        let Some(thread) = db.find(kinds::THREAD, &entry.thread_id)? else {
            return Ok(());
        };
        if thread.owner_id != entry.owner_id {
            return Ok(());
        }
        threads::attachments::resolve_history(db, &thread, std::slice::from_mut(&mut entry))?;
        let settled =
            matches!(entry.kind, EntryContent::Question { .. }) && questions.remove(&entry.turn_id);
        self.push(Audience::thread(&thread), Change::Entry { entry })?;
        if settled {
            self.question(db, &thread)?;
        }
        Ok(())
    }

    fn question(&mut self, db: &Db, thread: &Thread) -> Result<()> {
        let question = threads::pending_question(db, thread)?;
        self.push(
            Audience::thread(thread),
            Change::Question {
                thread_id: thread.thread_id.clone(),
                turn_id: thread.turn_id.clone(),
                question,
            },
        )
    }
}
