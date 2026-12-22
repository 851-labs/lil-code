//! One reader and one writer own the app-server pipes. Each caller gets a
//! bounded inbox for the lifetime of one turn. No runtime or provider account
//! is shared by the routing layer.

mod table;

#[cfg(test)]
mod tests;

use crate::peer::wire::{self, Token, closed, invalid};
use anyhow::Result;
use serde_json::Value;
use std::{
    io::{self, ErrorKind},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use table::Table;
use tokio::{
    io::{AsyncBufRead, AsyncWrite, BufReader},
    process::{ChildStdin, ChildStdout},
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot, watch},
};

const ROUTES: usize = 32;
// Small text deltas can arrive far faster than durable transcript writes.
// Keep a separate byte ceiling so a burst of larger frames cannot use this
// many full-size payloads.
const FRAMES: usize = 2048;
const BUDGET: usize = 16 * 1024 * 1024;
const INBOX_BUDGET: usize = 4 * 1024 * 1024;
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(2);

struct Frame {
    value: Value,
    _budget: OwnedSemaphorePermit,
    _inbox: OwnedSemaphorePermit,
}

pub(crate) struct Router(Arc<Shared>);

pub(crate) struct Route {
    binding: Binding,
    inbox: mpsc::Receiver<Frame>,
    auth_lost: bool,
}

/// Separate from Route so the transport owner can bind a verified thread
/// while the protocol still borrows the virtual peer.
#[derive(Clone)]
pub(crate) struct Binding {
    shared: Arc<Shared>,
    token: Token,
}

struct Shared {
    table: Mutex<Table>,
    outbound: Arc<Semaphore>,
    runtime: Handle,
}

impl Router {
    pub(crate) fn new(input: ChildStdin, reader: BufReader<ChildStdout>) -> Self {
        Self::connect(input, reader)
    }

    fn connect(
        input: impl AsyncWrite + Unpin + Send + 'static,
        reader: impl AsyncBufRead + Unpin + Send + 'static,
    ) -> Self {
        let (writer, queue) = mpsc::channel(64);
        let (stop, stopped) = watch::channel(false);
        let outbound = Arc::new(Semaphore::new(BUDGET));
        let shared = Arc::new(Shared {
            table: Mutex::new(Table::new(writer, outbound.clone(), stop)),
            outbound,
            runtime: Handle::current(),
        });
        wire::start(input, reader, queue, stopped, &shared);
        Self(shared)
    }

    pub(crate) fn alive(&self) -> bool {
        self.0.lock().failure.is_none()
    }

    pub(crate) fn shutdown(&self) {
        self.0.lock().stop(ErrorKind::ConnectionAborted);
    }

    pub(crate) fn route(&self) -> Result<Route> {
        let (tx, inbox) = mpsc::channel(FRAMES);
        let token = self.0.lock().open(tx)?;
        Ok(Route {
            binding: Binding {
                shared: self.0.clone(),
                token,
            },
            inbox,
            auth_lost: false,
        })
    }
}

impl Drop for Router {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl wire::Dispatch for Shared {
    fn claim_write(&self, token: Token, callback: Option<&Value>) -> bool {
        self.lock().claim_write(token, callback)
    }

    fn receive(self: &Arc<Self>, value: Value, size: usize) -> io::Result<()> {
        let overflow = self.lock().receive(value, size)?;
        if let Some(token) = overflow {
            self.retire(token, false);
        }
        Ok(())
    }

    fn stop(&self, error: ErrorKind) {
        self.lock().stop(error);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|e| {
            let mut table = e.into_inner();
            table.stop(ErrorKind::ConnectionAborted);
            table
        })
    }

    fn retire(self: &Arc<Self>, token: Token, finished: bool) {
        let mut table = self.lock();
        match table.retire(token, finished) {
            Ok(false) => {}
            Ok(true) => {
                // Never leave a live turn without its owner. Keep the other
                // routes open only if the interrupt and terminal both arrive.
                let weak = Arc::downgrade(self);
                let expires = tokio::time::Instant::now() + INTERRUPT_TIMEOUT;
                self.runtime.spawn(async move {
                    tokio::time::sleep_until(expires).await;
                    if let Some(shared) = weak.upgrade() {
                        let mut table = shared.lock();
                        if table.interrupting(token) {
                            table.stop(ErrorKind::TimedOut);
                        }
                    }
                });
            }
            Err(e) => table.stop(e.kind()),
        }
    }
}

impl Binding {
    pub(crate) fn bind(&self, thread_id: &str) -> Result<()> {
        self.shared.lock().bind(self.token, thread_id, true)?;
        Ok(())
    }

    pub(crate) fn finish(&self) {
        self.shared.retire(self.token, true);
    }
}

impl Route {
    pub(crate) fn binding(&self) -> Binding {
        self.binding.clone()
    }

    pub(crate) async fn send(&mut self, value: Value) -> io::Result<()> {
        let Binding { shared, token } = &self.binding;
        let (ack, written) = oneshot::channel();
        let packet = wire::Packet::new(&value, &shared.outbound, Some((*token, ack)))?;
        shared.lock().send(*token, &value, packet)?;
        drop(value);
        written.await.map_err(|_| closed())?
    }

    // recv is the only suspension point. A losing select! branch cannot
    // consume a partial message or strand an approval in a detached task.
    pub(crate) async fn recv(&mut self) -> io::Result<Value> {
        let frame = self.inbox.recv().await;
        let table = self.binding.shared.lock();
        match table.failure {
            Some(ErrorKind::PermissionDenied) if !self.auth_lost => {
                self.auth_lost = true;
                // Let the existing provider validator classify the loss. No
                // account metadata is forwarded to another conversation.
                return Ok(
                    serde_json::json!({"method":"account/updated","params":{"authMode":null}}),
                );
            }
            // Preserve already accepted text before a physical disconnect.
            // A queued provider callback no longer has a live requester.
            Some(ErrorKind::UnexpectedEof)
                if frame.as_ref().is_some_and(|f| {
                    f.value.get("method").is_none() || f.value.get("id").is_none()
                }) => {}
            Some(error) => return Err(error.into()),
            None if !table.active(self.binding.token) => return Err(closed()),
            None => {}
        }
        frame
            .map(|frame| frame.value)
            .ok_or_else(|| table.failure.unwrap_or(ErrorKind::BrokenPipe).into())
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        self.binding.shared.retire(self.binding.token, false);
    }
}
