//! Queue commands run inside the API's receipt transaction.

use super::{Entry, Queue, dispatch, original_grant, stale_turn, steering, validate_prompt};
use crate::{
    Change,
    api::Call,
    error::{Error, Result},
    threads::delegation,
    uid,
};
use lil_code_protocol::{
    Ack, QueueAdd, QueueItem, QueueQuery, QueueReceipt, QueueRemove, QueueResume, QueueUpdate,
    QueueView, Receipt, Status,
};

impl Call<'_> {
    pub(crate) fn queue_list(&self, input: QueueQuery) -> Result<QueueView> {
        let thread = self.queue_thread(&input.thread_id)?;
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

    pub(crate) fn queue_add(&mut self, input: QueueAdd) -> Result<QueueReceipt> {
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
            prompt: input.prompt,
        });
        queue.save(self.db, &thread.thread_id)?;
        self.changed = Some(Change::Project(thread.project_id));
        Ok(QueueReceipt {
            thread_id: thread.thread_id,
            queue_id: id,
        })
    }

    pub(crate) fn queue_update(&mut self, input: QueueUpdate) -> Result<Ack> {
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
            Call::new(self.app, self.db, &grant).inputs(&thread, ids.clone(), String::new())?;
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
        self.changed = Some(Change::Project(thread.project_id));
        Ok(Ack { ok: true })
    }

    pub(crate) fn queue_remove(&mut self, input: QueueRemove) -> Result<Ack> {
        let thread = self.queue_thread(&input.thread_id)?;
        let mut queue = Queue::get(self.db, &thread.thread_id)?;
        let index = queue.index(self.grant, &input.queue_id)?;
        queue.items.remove(index);
        queue.save(self.db, &thread.thread_id)?;
        self.changed = Some(Change::Project(thread.project_id));
        Ok(Ack { ok: true })
    }

    pub(crate) fn queue_resume(&mut self, input: QueueResume) -> Result<Receipt> {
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
        self.changed = Some(Change::Project(thread.project_id.clone()));
        let (receipt, effect) = dispatch::prepare(self.app, self.db, thread, queue)?;
        self.effect = Some(effect);
        Ok(receipt)
    }
}
