//! The last assistant message of each running turn belongs to the app, so
//! dropping a provider future cannot lose its unsaved output.
//!
//! Lock order is always the database first, then this registry. Never acquire
//! the database while holding the registry, or hold either across an await.
//! The profile lock serializes publication with cancellation, revocation and
//! completion, including the gap between a commit and its notification.

use crate::threads::interaction;
use crate::{App, Result, db::Db, uid};
use miso_protocol::{Entry, EntryContent, MessagePhase, Role, TextDelta, Thread};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};
// Even six JSON bytes per input byte leaves 4 KiB for IDs and SSE framing.
const DELTA_BYTES: usize = 2048;

#[derive(Default)]
pub(crate) struct Registry {
    messages: Mutex<HashMap<String, Message>>,
    // A key can rotate while a question is waiting. Check the original
    // credential before committing an answer, even after such a rotation.
    questions: Mutex<HashMap<String, miso_agents::Provider>>,
}

pub(crate) struct QuestionGuard<'a> {
    registry: &'a Registry,
    id: String,
}

impl Drop for QuestionGuard<'_> {
    fn drop(&mut self) {
        self.registry
            .questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

struct Message {
    entry: Entry,
    dirty: bool,
}

impl Registry {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Message>> {
        self.messages.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn guard_question(
        &self,
        id: &str,
        provider: &miso_agents::Provider,
    ) -> QuestionGuard<'_> {
        self.questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.into(), provider.clone());
        QuestionGuard {
            registry: self,
            id: id.into(),
        }
    }

    pub(crate) fn accepts(&self, id: &str, text: &str) -> bool {
        self.questions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .is_some_and(|provider| !provider.contains_credential(text))
    }

    pub(crate) fn current(&self, thread: &Thread) -> Option<Entry> {
        let messages = self.lock();
        let entry = &messages.get(&thread.turn_id)?.entry;
        (entry.thread_id == thread.thread_id && entry.owner_id == thread.owner_id)
            .then(|| entry.clone())
    }

    pub(crate) fn tail(&self, id: &str) -> Option<(u64, usize)> {
        let live = self.lock();
        let entry = &live.get(id)?.entry;
        Some((entry.position, entry.message()?.text.len()))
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
            .map(|m| m.entry.clone());
        if let Some(entry) = pending {
            interaction::save(db, &entry)?;
            db.checkpointed(&entry.entry_id);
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
    pub(crate) fn append_text(
        &self,
        thread: &Thread,
        position: u64,
        phase: Option<MessagePhase>,
        mut text: &str,
    ) -> Option<String> {
        let mut created = None;
        let mut messages = self.live.lock();
        let message = messages
            .entry(thread.turn_id.clone())
            .or_insert_with(|| Message {
                entry: Entry {
                    thread_id: thread.thread_id.clone(),
                    turn_id: thread.turn_id.clone(),
                    owner_id: thread.owner_id.clone(),
                    entry_id: {
                        let id = uid();
                        created = Some(id.clone());
                        id
                    },
                    position,
                    kind: EntryContent::Message(miso_protocol::Message {
                        role: Role::Assistant,
                        phase,
                        text: String::new(),
                        attachments: vec![],
                    }),
                },
                dirty: false,
            });
        let entry = &mut message.entry;
        let EntryContent::Message(body) = &mut entry.kind else {
            return None;
        };
        while !text.is_empty() {
            let (part, rest) = text.split_at(text.floor_char_boundary(DELTA_BYTES));
            let offset = body.text.len() as u64;
            body.text.push_str(part);
            message.dirty = true;
            let delta = TextDelta {
                thread_id: entry.thread_id.clone(),
                turn_id: entry.turn_id.clone(),
                entry_id: entry.entry_id.clone(),
                position: entry.position,
                offset,
                text: part.into(),
            };
            self.journal.text(thread, delta, body.phase);
            text = rest;
        }
        created
    }
}
