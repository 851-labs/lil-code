//! A host-local table. A shell being opened reserves a slot, but only
//! published sessions can be discovered by a client.
use crate::{Error, Origin, Result, Session, Size};
use lil_code_protocol::Terminal;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, Weak},
};

const MAX_TERMINALS: usize = 16;

/// A shell awaiting publication. Dropping this handle cancels the open.
#[must_use = "publish the shell or drop it to cancel"]
pub struct Opening(Arc<Session>);

enum Slot {
    Pending(Weak<Session>),
    Published(Arc<Session>),
}

impl Slot {
    fn published(&self) -> Option<&Arc<Session>> {
        match self {
            Self::Published(session) => Some(session),
            Self::Pending(_) => None,
        }
    }

    fn session(&self) -> Option<Arc<Session>> {
        match self {
            Self::Published(session) => Some(session.clone()),
            Self::Pending(session) => session.upgrade(),
        }
    }
}

#[derive(Default)]
struct State {
    slots: BTreeMap<String, Slot>,
    closed: bool,
}

/// Host-local shell registry. Exited sessions occupy a slot until closed,
/// allowing disconnected clients to retrieve the final output and exit code.
#[derive(Default)]
pub struct Registry(Mutex<State>);

impl Registry {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Start a shell in a pinned directory, reserving one of 16 slots.
    /// Return its initial metadata and a handle for [`Self::publish`].
    pub fn open(&self, id: String, origin: Origin, size: Size) -> Result<(Terminal, Opening)> {
        let mut state = self.state();
        // Dropping an unpublished shell releases its reservation without
        // taking the registry lock. Clear expired weak references on demand.
        state.slots.retain(|_, slot| slot.session().is_some());
        if state.closed || state.slots.contains_key(&id) {
            return Err(Error::Unavailable);
        }
        if state.slots.len() >= MAX_TERMINALS {
            return Err(Error::Limit);
        }
        let (info, session) = Session::start(id.clone(), origin, size)?;
        let session = Arc::new(session);
        state
            .slots
            .insert(id, Slot::Pending(Arc::downgrade(&session)));
        Ok((info, Opening(session)))
    }

    /// Make this registry's pending session visible unless it was closed.
    /// A late publication can never replace another shell with the same ID.
    pub fn publish(&self, Opening(session): Opening) {
        let mut state = self.state();
        if let Some(slot) = state.slots.get_mut(&session.info().terminal_id)
            && let Slot::Pending(pending) = slot
            && pending.ptr_eq(&Arc::downgrade(&session))
        {
            *slot = Slot::Published(session);
        }
    }

    /// Look up a published session. The caller must check its origin.
    pub fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.state().slots.get(id)?.published().cloned()
    }

    /// Return published handles in ID order, without applying access policy.
    pub fn list(&self) -> Vec<Arc<Session>> {
        self.state()
            .slots
            .values()
            .filter_map(Slot::published)
            .cloned()
            .collect()
    }

    /// Whether a published shell is still running.
    pub fn running(&self) -> bool {
        self.state()
            .slots
            .values()
            .filter_map(Slot::published)
            .any(|s| s.running())
    }

    /// Remove and stop shells selected by ID and launch details, including
    /// pending opens. The predicate runs under the registry lock.
    pub fn close_where(&self, mut matches: impl FnMut(&str, &Origin) -> bool) {
        let mut closing = Vec::new();
        self.state().slots.retain(|id, slot| {
            let Some(session) = slot.session() else {
                return false;
            };
            if matches(id, session.origin()) {
                session.stop();
                closing.push(session);
                return false;
            }
            true
        });
        // Reap without the registry lock. Signal every shell before waiting.
        drop(closing);
    }

    /// Permanently prevent new sessions and signal every shell to stop.
    pub fn shutdown(&self) {
        let slots = {
            let mut state = self.state();
            state.closed = true;
            std::mem::take(&mut state.slots)
        };
        for session in slots.values().filter_map(Slot::session) {
            session.stop();
        }
    }
}

impl Drop for Registry {
    fn drop(&mut self) {
        self.shutdown();
    }
}
