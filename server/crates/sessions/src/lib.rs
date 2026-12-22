//! A profile owns a bounded set of agent workers. Reserve a conversation
//! before launch. Only explicit success returns a worker to the idle queue.
//! Dropping a turn, including cancellation, retires its worker.
//!
//! A key locates a candidate. Callers must still verify its current authority.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::Duration,
};
use tokio::time::{Instant, sleep_until};

/// Maximum resident and idle worker counts, and time since last use.
#[derive(Clone, Copy)]
pub struct Limits {
    /// Bounds active reservations plus idle workers. Zero disables admission.
    pub total: usize,
    /// Maximum idle workers. Zero releases each worker on completion.
    pub idle: usize,
    /// A worker at this age is never returned, even if its timer is delayed.
    pub timeout: Duration,
}

/// Admission failed before any provider input was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// This key is already reserved by a turn.
    Busy,
    /// All slots are busy.
    Full,
    /// The embedding server has stopped accepting work.
    Closed,
}

struct Entry<K, W> {
    key: K,
    worker: W,
    deadline: Instant,
}

struct State<K, W> {
    // Clear the flag if authority changes while a slot is in use.
    active: HashMap<K, bool>,
    idle: VecDeque<Entry<K, W>>,
    closed: bool,
    reaper: bool,
}

impl<K: Eq, W> State<K, W> {
    fn take_idle(&mut self, key: &K) -> Option<Entry<K, W>> {
        let index = self.idle.iter().position(|entry| &entry.key == key)?;
        self.idle.remove(index)
    }
}

/// A profile's owner of idle workers. Timers never hold a strong reference
/// while sleeping. Dropping the manager also releases all idle workers.
pub struct Manager<K, W> {
    state: Arc<Mutex<State<K, W>>>,
    limits: Limits,
}

fn lock<T>(state: &Mutex<T>) -> MutexGuard<'_, T> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl<K: Clone + Eq + Hash, W> Manager<K, W> {
    /// An empty pool. No tasks or workers start until the first use.
    pub fn new(limits: Limits) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                active: HashMap::new(),
                idle: VecDeque::new(),
                closed: false,
                reaper: false,
            })),
            limits,
        }
    }

    /// Reserve capacity synchronously before any asynchronous startup.
    /// Active workers are never evicted to make room for another turn.
    pub fn reserve(&self, key: K) -> Result<Lease<'_, K, W>, Refusal> {
        let mut state = lock(&self.state);
        if state.closed {
            return Err(Refusal::Closed);
        }
        if state.active.contains_key(&key) {
            return Err(Refusal::Busy);
        }
        if state.active.len() >= self.limits.total {
            return Err(Refusal::Full);
        }
        let candidate = state.take_idle(&key);
        let retiring = if state.active.len() + state.idle.len() >= self.limits.total {
            state.idle.pop_front()
        } else {
            None
        };
        state.active.insert(key.clone(), true);
        drop(state);
        // Process cleanup can block or call into the owner. Always run it
        // outside the mutex, including when a late timer missed its deadline.
        drop(retiring);
        let worker = candidate
            .filter(|item| item.deadline > Instant::now())
            .map(|item| item.worker);
        Ok(Lease {
            manager: self,
            key: Some(key),
            worker,
        })
    }

    /// Retire this conversation's worker, including after a racing completion.
    pub fn retire(&self, key: &K) {
        let mut state = lock(&self.state);
        if let Some(keep) = state.active.get_mut(key) {
            *keep = false;
        }
        let old = state.take_idle(key);
        drop(state);
        drop(old);
    }

    /// Forget idle workers after an authority change. Active turns revalidate
    /// separately and cannot put their previous workers back into circulation.
    pub fn invalidate(&self) {
        self.clear(false);
    }

    /// Close admission and release idle workers. The caller cancels active turns.
    pub fn close(&self) {
        self.clear(true);
    }

    fn clear(&self, close: bool) {
        let mut state = lock(&self.state);
        state.closed |= close;
        for keep in state.active.values_mut() {
            *keep = false;
        }
        let idle = std::mem::take(&mut state.idle);
        drop(state);
        drop(idle);
    }
}

/// A reservation belongs to exactly one turn. Dropping a partially written
/// request cannot return its stream to another caller.
pub struct Lease<'a, K: Eq + Hash, W> {
    manager: &'a Manager<K, W>,
    key: Option<K>,
    worker: Option<W>,
}

impl<K: Eq + Hash, W> Drop for Lease<'_, K, W> {
    fn drop(&mut self) {
        drop(self.worker.take());
        if let Some(key) = &self.key {
            lock(&self.manager.state).active.remove(key);
        }
    }
}

impl<K: Eq + Hash + Send + 'static, W: Send + 'static> Lease<'_, K, W> {
    /// Take a previously parked worker for identity and liveness checks.
    pub fn take(&mut self) -> Option<W> {
        self.worker.take()
    }

    /// Accept a worker for reuse after a successful turn. Retire the oldest
    /// idle worker on overflow. Revocation wins over late returns.
    pub fn park(mut self, worker: W) {
        drop(self.worker.take());
        let limits = self.manager.limits;
        if limits.idle == 0 || limits.timeout.is_zero() {
            return;
        }
        let mut state = lock(&self.manager.state);
        let Some(deadline) = Instant::now().checked_add(limits.timeout) else {
            return;
        };
        let Some(key) = self.key.take() else { return };
        if state.active.remove(&key) != Some(true) {
            return;
        }
        state.idle.push_back(Entry {
            key,
            worker,
            deadline,
        });
        let old = if state.idle.len() > limits.idle {
            state.idle.pop_front()
        } else {
            None
        };
        if !state.reaper {
            state.reaper = true;
            tokio::spawn(expire(Arc::downgrade(&self.manager.state)));
        }
        drop(state);
        drop(old);
    }
}

// All deadlines use the same timeout. New arrivals cannot precede the oldest
// remaining deadline, so a single sleeper suffices even during heavy churn.
async fn expire<K, W>(weak: Weak<Mutex<State<K, W>>>) {
    loop {
        let next = {
            let Some(shared) = weak.upgrade() else { return };
            let mut state = lock(&shared);
            let Some(front) = state.idle.front() else {
                state.reaper = false;
                return;
            };
            let deadline = front.deadline;
            if deadline <= Instant::now() {
                let old = state.idle.pop_front();
                drop(state);
                drop(old);
                continue;
            }
            deadline
        };
        sleep_until(next).await;
    }
}
