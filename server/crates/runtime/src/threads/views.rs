//! Combine replicated thread records with this device's paths and approvals.
//! Organization flags can be updated even when the execution owner is asleep.

use super::pending;
use crate::{
    Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
};
use miso_protocol::{
    Access, Ack, Grant, Patch, Review, Snapshot, Thread, ThreadQuery, ThreadUpdate, Threads,
    ThreadsQuery,
};
use miso_store::kinds;

pub(crate) fn view(db: &Db, mut thread: Thread) -> Result<Thread> {
    if thread.access != Access::None && thread.project_id.is_some() && thread.owner_id == db.id() {
        thread.path = db
            .checkout_path(&thread.thread_id)?
            .map(|path| path.display().to_string());
    } else {
        thread.path = None;
    }
    thread.pinned = db.find(kinds::PIN, &thread.thread_id)?.unwrap_or(false);
    thread.archived = db
        .find(kinds::ORGANIZATION, &thread.thread_id)?
        .unwrap_or(false);
    if let Some(title) = db.find(kinds::TITLE, &thread.thread_id)? {
        thread.title = title;
    }
    Ok(thread)
}

pub(crate) fn pending_question(
    db: &Db,
    thread: &Thread,
) -> Result<Option<miso_protocol::Question>> {
    if thread.owner_id != db.id() || thread.status != miso_protocol::Status::Waiting {
        return Ok(None);
    }
    super::interaction::pending(db, &thread.thread_id, &thread.turn_id)
}

impl super::Scope<'_> {
    fn visible(&self, thread: &Thread) -> bool {
        self.grant
            .permits_thread(thread.project_id.as_deref(), thread.account_id.as_deref())
    }

    pub(super) fn thread(&self, id: &str) -> Result<Thread> {
        let thread: Thread = self.db.get(kinds::THREAD, id)?;
        if !self.visible(&thread) {
            return Err(Error::forbidden());
        }
        Ok(thread)
    }

    pub(crate) fn update_thread(&self, input: ThreadUpdate) -> Result<Pending<Ack>> {
        let thread = self.thread(&input.thread_id)?;
        let fields = input.pinned.is_some() || input.archived.is_some() || input.title.is_some();
        if let Some(placement) = input.placement {
            let db = self.shared_layout()?;
            if fields {
                return Err(Error::invalid("Send placement on its own"));
            }
            db.place_thread(&input.thread_id, placement)?;
        } else if !fields {
            return Err(Error::invalid(
                "Choose a title, pin, archive or placement change",
            ));
        }
        // Keep presentation separate from the execution owner's signed
        // thread. A later turn can update the head without undoing a rename.
        if let Some(title) = input.title {
            if !miso_protocol::valid_label(&title, 200)
                || self.db.contains_credential(&title, None)?
            {
                return Err(Error::invalid("Choose a valid conversation title"));
            }
            self.db.put(kinds::TITLE, &input.thread_id, &title)?;
        }
        if let Some(pinned) = input.pinned {
            self.db.set_pinned(&input.thread_id, pinned)?;
        }
        if let Some(archived) = input.archived {
            self.db
                .put(kinds::ORGANIZATION, &input.thread_id, &archived)?;
        }
        Ok(Pending::new(Ack { ok: true }).notify(Change::thread(&thread)))
    }

    pub(crate) fn threads(&self, input: ThreadsQuery) -> Result<Threads> {
        Ok(Threads {
            threads: self.db.thread_summaries(self.grant, &input)?,
        })
    }

    pub(crate) fn snapshot(&self, app: &crate::App, input: ThreadQuery) -> Result<Snapshot> {
        let thread = view(self.db, self.thread(&input.thread_id)?)?;
        let limit = input.limit.unwrap_or(20);
        if !(1..=100).contains(&limit) {
            return Err(Error::invalid("Use a page size from 1 to 100 turns"));
        }
        let mut page = self.db.page(&thread, input.before, limit)?;
        if thread.status.active()
            && thread.owner_id == self.db.id()
            && page.turns.iter().any(|turn| turn.turn_id == thread.turn_id)
            && let Some(entry) = app.live.current(&thread)
        {
            if let Some(saved) = page
                .entries
                .iter_mut()
                .find(|saved| saved.entry_id == entry.entry_id)
            {
                *saved = entry;
            } else {
                // The active turn is newest and its live message is always last.
                page.entries.push(entry);
            }
        }
        super::attachments::resolve_history(self.db, &thread, &mut page.entries)?;
        let pending = pending(self.db, &thread)?.into_iter().collect();
        let question = pending_question(self.db, &thread)?;
        Ok(Snapshot {
            cursor: app.journal.cursor(),
            question,
            seq: self.db.revision()?,
            thread,
            turns: page.turns,
            entries: page.entries,
            pending,
            before: page.before,
        })
    }
}

pub(crate) fn review(db: &Db, grant: &Grant, input: Review) -> Result<Patch> {
    let thread = super::Scope { db, grant }.thread(&input.thread_id)?;
    let id = input.turn_id.as_ref().unwrap_or(&thread.turn_id);
    let patch = db.get(kinds::PATCH, id)?;
    if patch.thread_id != thread.thread_id
        || patch.owner_id != thread.owner_id
        || &patch.turn_id != id
    {
        return Err(Error::missing());
    }
    if !crate::projects::protection::safe_patch(db, &patch)? {
        return Ok(crate::projects::protection::unavailable(&patch));
    }
    Ok(patch)
}
