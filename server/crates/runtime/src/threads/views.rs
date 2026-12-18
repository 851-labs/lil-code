//! Combine replicated thread records with this device's paths and approvals.
//! Organization flags can be updated even when the execution owner is asleep.

use super::pending;
use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
};
use lil_code_protocol::{
    Ack, Patch, Review, Snapshot, Thread, ThreadQuery, ThreadUpdate, Threads, ThreadsQuery,
};

fn view(db: &Db, mut thread: Thread) -> Result<Thread> {
    if thread.owner_id == db.id() {
        thread.path = db.local::<String>("checkout", &thread.thread_id)?;
    } else {
        thread.path = None;
    }
    thread.pinned = flag(db, "pin", &thread.thread_id)?;
    thread.archived = flag(db, "organization", &thread.thread_id)?;
    Ok(thread)
}

fn flag(db: &Db, kind: &str, id: &str) -> Result<bool> {
    match db.get(kind, id) {
        Ok(v) => Ok(v),
        Err(e) if e.code == "not_found" => Ok(false),
        Err(e) => Err(e),
    }
}

impl super::Scope<'_> {
    pub(crate) fn thread(&self, id: &str) -> Result<Thread> {
        let thread: Thread = self.db.get("thread", id)?;
        if !self.grant.permits(&thread.project_id) {
            return Err(Error::forbidden());
        }
        Ok(thread)
    }
}

impl Call<'_> {
    pub(crate) fn update_thread(&mut self, input: ThreadUpdate) -> Result<Ack> {
        let thread = self.scope().thread(&input.thread_id)?;
        if let Some(pinned) = input.pinned {
            self.db.put("pin", &input.thread_id, &pinned)?;
        }
        if let Some(archived) = input.archived {
            self.db.put("organization", &input.thread_id, &archived)?;
        }
        self.changed = Some(Change::Project(thread.project_id));
        Ok(Ack { ok: true })
    }

    pub(crate) fn threads(&self, input: ThreadsQuery) -> Result<Threads> {
        let mut threads = vec![];
        for thread in self.db.list::<Thread>("thread")? {
            if self.grant.permits(&thread.project_id)
                && input
                    .project_id
                    .as_ref()
                    .is_none_or(|id| id == &thread.project_id)
            {
                let thread = view(self.db, thread)?;
                if input.include_archived || !thread.archived {
                    threads.push(thread);
                }
            }
        }
        threads.sort_by_key(|thread| std::cmp::Reverse((thread.pinned, thread.updated_at)));
        Ok(Threads { threads })
    }

    pub(crate) fn snapshot(&self, input: ThreadQuery) -> Result<Snapshot> {
        let thread = view(self.db, self.scope().thread(&input.thread_id)?)?;
        let limit = input.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) {
            return Err(Error::invalid("Use a page size from 1 to 100 turns"));
        }
        let mut page = self.db.page(&thread, input.before, limit)?;
        super::attachments::resolve_history(self.db, &thread, &mut page.items)?;
        let pending = pending(self.db, &thread)?.into_iter().collect();
        Ok(Snapshot {
            seq: self.db.revision()?,
            thread,
            turns: page.turns,
            items: page.items,
            pending,
            before: page.before,
        })
    }

    pub(crate) fn review(&self, input: Review) -> Result<Patch> {
        let thread = self.scope().thread(&input.thread_id)?;
        let id = input.turn_id.as_ref().unwrap_or(&thread.turn_id);
        let patch = self.db.get::<Patch>("patch", id)?;
        if patch.thread_id != thread.thread_id
            || patch.owner_id != thread.owner_id
            || &patch.turn_id != id
        {
            return Err(Error::missing());
        }
        if !crate::projects::protection::safe_patch(self.db, &patch)? {
            return Ok(crate::projects::protection::unavailable(&patch));
        }
        Ok(patch)
    }
}
