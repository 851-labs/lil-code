//! Writers hold the profile lock from the save or live append through
//! publication. Readers of the journal never acquire it while holding the
//! journal lock. Each subscriber retains only its position between polls.

mod project;

use crate::{Result, db::Db, uid};
use miso_protocol::{
    Change, ChangeEvent, Grant, MAX_CHANGE_BYTES as MAX_BYTES, MAX_CHANGES as MAX_EVENTS,
    MessagePhase, TextDelta, Thread,
};
use miso_store::{Observer, Writes};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::watch;

/// A JSON event ready for SSE framing.
pub struct Frame {
    /// The event name, also present as type in the JSON.
    pub name: &'static str,
    /// Serialized once for all authorized subscribers.
    pub data: Arc<str>,
    /// Only the last visible frame of a commit has a resume ID.
    pub id: Option<String>,
}

enum Audience {
    Shared,
    Project(String),
    FilteredProject(String),
    Thread(Option<String>, Option<String>),
}

impl Audience {
    fn thread(thread: &Thread) -> Self {
        Self::Thread(thread.project_id.clone(), thread.account_id.clone())
    }

    fn permits(&self, grant: &Grant) -> bool {
        match self {
            Self::Shared => grant.unrestricted(),
            Self::Project(id) => grant.permits(id),
            Self::FilteredProject(id) => !grant.unrestricted() && grant.permits(id),
            Self::Thread(project, account) => {
                grant.permits_thread(project.as_deref(), account.as_deref())
            }
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Shared => 0,
            Self::Project(id) | Self::FilteredProject(id) => id.len(),
            Self::Thread(project, account) => {
                project.as_ref().map_or(0, String::len) + account.as_ref().map_or(0, String::len)
            }
        }
    }
}

struct Record {
    audience: Audience,
    name: &'static str,
    data: Arc<str>,
}

struct Batch {
    cursor: String,
    records: Vec<Record>,
    bytes: usize,
}

impl Batch {
    fn push(&mut self, audience: Audience, change: Change) -> Result<()> {
        let name = change.name();
        let data = serde_json::to_string(&ChangeEvent {
            cursor: self.cursor.clone(),
            change,
        })?;
        // Reserve for the Arc header and spare capacity when the vector grows.
        self.bytes +=
            data.len() + audience.bytes() + 2 * (size_of::<Record>() + size_of::<usize>());
        if self.records.len() >= MAX_EVENTS || self.bytes > MAX_BYTES {
            return Err(crate::Error::internal());
        }
        self.records.push(Record {
            name,
            audience,
            data: data.into(),
        });
        Ok(())
    }
}

#[derive(Default)]
struct History {
    through: u64,
    batches: VecDeque<Batch>,
    count: usize,
    bytes: usize,
}

impl History {
    fn append(&mut self, batch: Batch) {
        self.through += 1;
        self.bytes += batch.bytes;
        self.count += batch.records.len();
        self.batches.push_back(batch);
        while self.bytes > MAX_BYTES || self.count > MAX_EVENTS {
            let Some(old) = self.batches.pop_front() else {
                break;
            };
            self.bytes -= old.bytes;
            self.count -= old.records.len();
        }
    }
}

pub(crate) struct Journal {
    instance: String,
    history: Mutex<History>,
    // Worker authority also changes on every new turn. Only changes
    // to bearer grants require stream subscribers to reauthenticate.
    grants: AtomicU64,
    wake: watch::Sender<()>,
}

impl Default for Journal {
    fn default() -> Self {
        Self {
            instance: uid(),
            history: Mutex::default(),
            grants: AtomicU64::new(0),
            wake: watch::channel(()).0,
        }
    }
}

pub(crate) enum Next {
    Wait,
    Reset,
    Event(Frame),
}

#[derive(Clone, Copy)]
pub(crate) struct Position {
    after: u64,
    index: usize,
}

impl Journal {
    fn lock(&self) -> MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn generation(&self) -> u64 {
        self.grants.load(Ordering::Acquire)
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<()> {
        self.wake.subscribe()
    }

    fn format(&self, position: u64) -> String {
        format!("{}.{position}", self.instance)
    }

    pub(crate) fn cursor(&self) -> String {
        self.format(self.lock().through)
    }

    pub(crate) fn position(&self, cursor: &str) -> Position {
        let after = cursor
            .split_once('.')
            .filter(|(instance, _)| *instance == self.instance)
            .and_then(|(_, s)| s.parse().ok())
            .filter(|n| self.format(*n) == cursor)
            .unwrap_or(u64::MAX);
        Position { after, index: 0 }
    }

    // Called by the sole writer under the profile lock. Do projection
    // and serialization outside the journal lock, even for large imports.
    fn publish(&self, build: impl FnOnce(&mut Batch) -> Result<()>) {
        let next = self.lock().through + 1;
        let mut batch = Batch {
            cursor: self.format(next),
            records: Vec::with_capacity(1),
            bytes: size_of::<Batch>() + self.instance.len() + 21,
        };
        if build(&mut batch).is_err() {
            // The save already succeeded. An unreadable or oversized commit
            // creates a gap for all cursors preceding this point.
            *self.lock() = History {
                through: next,
                ..Default::default()
            };
        } else if !batch.records.is_empty() {
            self.lock().append(batch);
        } else {
            return;
        }
        self.wake.send_replace(());
    }

    pub(crate) fn text(&self, thread: &Thread, delta: TextDelta, phase: Option<MessagePhase>) {
        self.publish(|batch| {
            batch.push(
                Audience::thread(thread),
                Change::Text {
                    delta,
                    phase,
                    owner_id: thread.owner_id.clone(),
                },
            )
        });
    }

    pub(crate) fn next(&self, position: &mut Position, grant: &Grant) -> Next {
        let history = self.lock();
        let oldest = history.through - history.batches.len() as u64;
        if position.after < oldest || position.after > history.through {
            return Next::Reset;
        }
        for batch in history
            .batches
            .iter()
            .skip((position.after - oldest) as usize)
        {
            let mut visible = batch
                .records
                .iter()
                .enumerate()
                .skip(position.index)
                .filter(|(_, record)| record.audience.permits(grant));
            if let Some((_, record)) = visible.next() {
                let id = if let Some((index, _)) = visible.next() {
                    position.index = index;
                    None
                } else {
                    position.after += 1;
                    position.index = 0;
                    Some(batch.cursor.clone())
                };
                return Next::Event(Frame {
                    name: record.name,
                    data: record.data.clone(),
                    id,
                });
            }
            position.after += 1;
            position.index = 0;
        }
        Next::Wait
    }
}

impl Observer for Journal {
    fn revoking(&self) {
        self.grants.fetch_add(1, Ordering::Release);
        self.wake.send_replace(());
    }

    fn committed(&self, db: &Db, writes: Writes) {
        self.publish(|batch| batch.project(db, writes));
    }
}

#[cfg(test)]
mod tests;
