//! The last assistant message of each running turn belongs to the app, so
//! dropping a provider future cannot lose its unsaved output.
//!
//! Lock order is always the database first, then this registry. Never acquire
//! the database while holding the registry, or hold either across an await.
//! The profile lock serializes publication with cancellation, revocation and
//! completion, including the gap between a commit and its notification.

use crate::{App, Change, Result, db::Db, uid};
use miso_protocol::{Item, TextDelta, Thread};
use miso_store::kinds;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};
use tokio::sync::broadcast::{Receiver, error::RecvError};

// Even six JSON bytes per input byte leaves 4 KiB for IDs and SSE framing.
const DELTA_BYTES: usize = 2048;

impl Change {
    /// Skip live text for waiters that reread state. Lag can hide a state
    /// change, so the caller must still receive it.
    pub(crate) async fn recv_non_text(
        events: &mut Receiver<Self>,
    ) -> std::result::Result<Self, RecvError> {
        loop {
            match events.recv().await? {
                Self::Thread { text: Some(_), .. } => continue,
                change => return Ok(change),
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Registry(Mutex<HashMap<String, Message>>);

struct Message {
    item: Item,
    dirty: bool,
}

impl Registry {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Message>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn current(&self, thread: &Thread) -> Option<Item> {
        let messages = self.lock();
        let item = &messages.get(&thread.turn_id)?.item;
        (item.thread_id == thread.thread_id && item.owner_id == thread.owner_id)
            .then(|| item.clone())
    }

    pub(crate) fn dirty(&self, id: &str) -> bool {
        self.lock().get(id).is_some_and(|message| message.dirty)
    }

    /// Stage the write in the caller's transaction. The caller retains the
    /// profile lock through commit, so the registry can be released during I/O.
    pub(crate) fn save(&self, db: &Db, id: &str) -> Result<()> {
        let pending = self
            .lock()
            .get(id)
            .filter(|m| m.dirty)
            .map(|m| m.item.clone());
        if let Some(item) = pending {
            db.put(kinds::ITEM, &item.item_id, &item)?;
        }
        Ok(())
    }

    pub(crate) fn saved(&self, id: &str) {
        if let Some(message) = self.lock().get_mut(id) {
            message.dirty = false;
        }
    }

    pub(crate) fn forget(&self, id: &str) {
        self.lock().remove(id);
    }
}

impl App {
    /// Publish under the same lock as the append, in byte offset order.
    pub(crate) fn append_text(&self, thread: &Thread, position: u64, mut text: &str) {
        let mut messages = self.live.lock();
        let message = messages
            .entry(thread.turn_id.clone())
            .or_insert_with(|| Message {
                item: Item {
                    thread_id: thread.thread_id.clone(),
                    turn_id: thread.turn_id.clone(),
                    owner_id: thread.owner_id.clone(),
                    item_id: uid(),
                    position,
                    role: "assistant".into(),
                    text: String::new(),
                    attachments: vec![],
                },
                dirty: false,
            });
        let item = &mut message.item;
        while !text.is_empty() {
            let (part, rest) = text.split_at(text.floor_char_boundary(DELTA_BYTES));
            let offset = item.text.len() as u64;
            item.text.push_str(part);
            message.dirty = true;
            self.notify(Change::Thread {
                project: thread.project_id.clone(),
                account: thread.account_id.clone(),
                text: Some(Arc::new(TextDelta {
                    thread_id: item.thread_id.clone(),
                    turn_id: item.turn_id.clone(),
                    item_id: item.item_id.clone(),
                    position: item.position,
                    offset,
                    text: part.into(),
                })),
            });
            text = rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;
    use tokio::sync::broadcast;

    #[tokio::test]
    async fn state_waiters_skip_text_but_receive_thread_changes_and_lag() {
        let (sender, mut events) = broadcast::channel(1);
        let thread = |text| Change::Thread {
            project: None,
            account: None,
            text,
        };
        let text = thread(Some(Arc::new(TextDelta {
            thread_id: "thread".into(),
            turn_id: "turn".into(),
            item_id: "item".into(),
            position: 2,
            offset: 0,
            text: "hello".into(),
        })));
        assert!(sender.send(text.clone()).is_ok());
        assert!(Change::recv_non_text(&mut events).now_or_never().is_none());
        assert!(sender.send(thread(None)).is_ok());
        assert!(matches!(
            Change::recv_non_text(&mut events).now_or_never(),
            Some(Ok(Change::Thread { text: None, .. }))
        ));

        // The missed event could be a revocation, even if only text follows.
        assert!(sender.send(Change::Access).is_ok());
        assert!(sender.send(text).is_ok());
        drop(sender);
        assert!(matches!(
            Change::recv_non_text(&mut events).await,
            Err(RecvError::Lagged(1))
        ));
        assert!(matches!(
            Change::recv_non_text(&mut events).await,
            Err(RecvError::Closed)
        ));
    }
}
