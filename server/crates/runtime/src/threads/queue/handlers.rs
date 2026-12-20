//! Queue commands run inside the API's receipt transaction.

use super::{
    Entry, Queue, dispatch, original_grant, require_owner, scope, stale_turn, steering,
    validate_prompt,
};
use crate::{
    Change,
    commit::Pending,
    error::{Error, Result},
    threads::{Scope, delegation},
    uid,
};
use lil_code_protocol::{
    Ack, QueueAdd, QueueItem, QueueQuery, QueueReceipt, QueueRemove, QueueResume, QueueUpdate,
    QueueView, Receipt, Status,
};

impl Scope<'_> {
    pub(crate) fn queue_list(&self, input: QueueQuery) -> Result<QueueView> {
        let thread = self.thread(&input.thread_id)?;
        require_owner(self.db, &thread)?;
        // The ordinary read grant suffices only for an accountless fake.
        if thread.agent != "fake" || thread.account_id.is_some() {
            scope(self.db, self.grant, &thread)?;
        }
        let queue = Queue::get(self.db, &thread.thread_id)?;
        let steering = steering::latest(self.db, &thread.thread_id)?;
        Ok(QueueView {
            thread_id: thread.thread_id,
            turn_id: thread.turn_id,
            items: queue
                .items
                .into_iter()
                .enumerate()
                .map(|(i, entry)| QueueItem {
                    queue_id: entry.id,
                    attachment_ids: entry.attachment_ids,
                    prompt: entry.prompt,
                    position: i + 1,
                })
                .collect(),
            paused_reason: queue.paused,
            steering,
        })
    }

    pub(crate) fn queue_add(&self, input: QueueAdd) -> Result<Pending<QueueReceipt>> {
        let thread = self.queue_thread(&input.thread_id)?;
        if delegation::is_child(self.db, &thread.thread_id)? {
            return Err(delegation::single_turn());
        }
        if thread.turn_id != input.turn_id
            || !matches!(thread.status, Status::Running | Status::Waiting)
        {
            return Err(stale_turn());
        }
        validate_prompt(self.db, &thread, &input.prompt)?;
        let mut queue = Queue::get(self.db, &thread.thread_id)?;
        let id = uid();
        self.inputs(&thread, input.attachment_ids.clone(), input.prompt.clone())?;
        queue.items.push(Entry {
            id: id.clone(),
            attachment_ids: input.attachment_ids,
            author: self.grant.client_id.clone(),
            access: thread.access,
            prompt: input.prompt,
        });
        queue.save(self.db, &thread.thread_id)?;
        let change = Change::thread(&thread);
        Ok(Pending::new(QueueReceipt {
            thread_id: thread.thread_id,
            queue_id: id,
        })
        .notify(change))
    }

    pub(crate) fn queue_update(&self, input: QueueUpdate) -> Result<Pending<Ack>> {
        let thread = self.queue_thread(&input.thread_id)?;
        let mut queue = Queue::get(self.db, &thread.thread_id)?;
        let index = queue.index(self.grant, &input.queue_id)?;
        if input.prompt.is_none() && input.position.is_none() && input.attachment_ids.is_none() {
            return Err(Error::invalid(
                "Provide a prompt, attachments or a position",
            ));
        }
        if let Some(ids) = input.attachment_ids {
            // An owner may edit another client's prompt. Dispatch still
            // uses that client's grant and its own upload permissions.
            let grant = original_grant(self.db, &queue.items[index].author, &thread)?;
            Scope {
                db: self.db,
                grant: &grant,
            }
            .inputs(&thread, ids.clone(), String::new())?;
            queue.items[index].attachment_ids = ids;
        }
        if let Some(prompt) = input.prompt {
            validate_prompt(self.db, &thread, &prompt)?;
            queue.items[index].prompt = prompt;
        }
        if let Some(position) = input.position {
            if !(1..=queue.items.len()).contains(&position) {
                return Err(Error::invalid(
                    "Position must be between 1 and the queue length",
                ));
            }
            let entry = queue.items.remove(index);
            queue.items.insert(position - 1, entry);
        }
        queue.save(self.db, &thread.thread_id)?;
        Ok(Pending::new(Ack { ok: true }).notify(Change::thread(&thread)))
    }

    pub(crate) fn queue_remove(&self, input: QueueRemove) -> Result<Pending<Ack>> {
        let thread = self.queue_thread(&input.thread_id)?;
        let mut queue = Queue::get(self.db, &thread.thread_id)?;
        let index = queue.index(self.grant, &input.queue_id)?;
        queue.items.remove(index);
        queue.save(self.db, &thread.thread_id)?;
        Ok(Pending::new(Ack { ok: true }).notify(Change::thread(&thread)))
    }

    pub(crate) fn queue_resume(
        &self,
        app: &crate::App,
        input: QueueResume,
    ) -> Result<Pending<Receipt>> {
        let thread = self.queue_thread(&input.thread_id)?;
        if thread.turn_id != input.turn_id || thread.status.active() {
            return Err(stale_turn());
        }
        let queue = Queue::get(self.db, &thread.thread_id)?;
        if queue.paused.is_none() || queue.index(self.grant, &input.queue_id)? != 0 {
            return Err(Error::conflict(
                "stale_queue",
                "Refresh the paused queue before resuming",
            ));
        }
        Ok(dispatch::prepare(app, self.db, thread, queue)?.pending())
    }
}
