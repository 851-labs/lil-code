//! The last assistant message of each running turn belongs to the app, so
//! dropping a provider future cannot lose its unsaved output.
//!
//! Lock order is always the database first, then this registry. Never acquire
//! the database while holding the registry, or hold either across an await.
//! The profile lock serializes publication with cancellation, revocation and
//! completion, including the gap between a commit and its notification.

use crate::{App, Change, Result, db::Db, uid};
use miso_protocol::{Item, TextDelta, Thread};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

// Even six JSON bytes per input byte leaves 4 KiB for IDs and SSE framing.
const DELTA_BYTES: usize = 2048;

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
            db.put("item", &item.item_id, &item)?;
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
