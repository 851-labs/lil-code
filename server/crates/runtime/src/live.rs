//! The last assistant message of each running turn belongs to the app, so
//! dropping a provider future cannot lose its unsaved output.
//!
//! Lock order is always the database first, then this registry. Never acquire
//! the database while holding the registry, or hold either across an await.
//! The profile lock serializes publication with cancellation, revocation and
//! completion, including the gap between a commit and its notification.

use crate::threads::interaction;
use crate::{App, Change, Result, db::Db, uid};
use miso_protocol::{Entry, EntryContent, MessagePhase, Role, TextDelta, Thread};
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
            self.journal.text(thread, delta.clone(), body.phase);
            self.notify(Change::Thread {
                project: thread.project_id.clone(),
                account: thread.account_id.clone(),
                text: Some(Arc::new(delta)),
            });
            text = rest;
        }
        created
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
            entry_id: "entry".into(),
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
