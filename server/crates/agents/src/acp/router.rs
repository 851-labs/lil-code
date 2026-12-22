//! One OpenCode connection for a small group of folderless conversations.
//! Every route owns one turn. Only the transport is shared. Provider requests
//! are refused here, even during setup, between prompts or after cancellation.

mod table;
#[cfg(test)]
mod tests;

use crate::peer::wire::{self, Dispatch, Packet, Token, closed, invalid};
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

const CHATS: usize = 4;
const FRAMES: usize = 2048;
const INBOX_BYTES: usize = 4 * 1024 * 1024;
const TOTAL_BYTES: usize = CHATS * INBOX_BYTES;
const CANCEL_TIMEOUT: Duration = Duration::from_secs(2);

struct Frame {
    value: Value,
    _global: OwnedSemaphorePermit,
    _inbox: OwnedSemaphorePermit,
}

pub(crate) struct Router(Arc<Shared>);

pub(crate) struct Route {
    shared: Arc<Shared>,
    token: Token,
    inbox: mpsc::Receiver<Frame>,
}

struct Shared {
    table: Mutex<Table>,
    outgoing: Arc<Semaphore>,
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
        let outgoing = Arc::new(Semaphore::new(TOTAL_BYTES));
        let shared = Arc::new(Shared {
            table: Mutex::new(Table::new(writer, outgoing.clone(), stop)),
            outgoing,
            runtime: Handle::current(),
        });
        wire::start(input, reader, queue, stopped, &shared);
        Self(shared)
    }

    pub(crate) fn alive(&self) -> bool {
        self.0.lock().failure.is_none()
    }

    pub(crate) fn route(&self, thread: &str, saved_id: Option<&str>) -> Result<Route> {
        let (sender, inbox) = mpsc::channel(FRAMES);
        let token = self.0.lock().open(thread, saved_id, sender)?;
        Ok(Route {
            shared: self.0.clone(),
            token,
            inbox,
        })
    }
}

impl Drop for Router {
    fn drop(&mut self) {
        self.0.stop(ErrorKind::ConnectionAborted);
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(|poison| {
            let mut table = poison.into_inner();
            table.stop(ErrorKind::ConnectionAborted);
            table
        })
    }

    fn retire(self: &Arc<Self>, token: Token) {
        let mut table = self.lock();
        match table.retire(token) {
            Ok(false) => {}
            Ok(true) => {
                // session/cancel is a notification. The original prompt's
                // response is the only proof the provider stopped that turn.
                let weak = Arc::downgrade(self);
                let deadline = tokio::time::Instant::now() + CANCEL_TIMEOUT;
                self.runtime.spawn(async move {
                    tokio::time::sleep_until(deadline).await;
                    if let Some(shared) = weak.upgrade() {
                        let mut table = shared.lock();
                        if table.draining(token) {
                            table.stop(ErrorKind::TimedOut);
                        }
                    }
                });
            }
            Err(err) => table.stop(err.kind()),
        }
    }
}

impl Dispatch for Shared {
    fn claim_write(&self, token: Token, callback: Option<&Value>) -> bool {
        callback.is_none() && self.lock().claim_write(token)
    }

    fn receive(self: &Arc<Self>, value: Value, size: usize) -> io::Result<()> {
        let overflow = self.lock().receive(value, size)?;
        if let Some(token) = overflow {
            self.retire(token);
        }
        Ok(())
    }

    fn stop(&self, error: ErrorKind) {
        self.lock().stop(error);
    }
}

impl Route {
    pub(crate) async fn send(&mut self, mut value: Value) -> io::Result<()> {
        let local = value["id"]
            .as_u64()
            .and_then(|id| u32::try_from(id).ok())
            .ok_or_else(invalid)?;
        let wire_id = self.shared.lock().next()?;
        value["id"] = Value::from(wire_id);
        let (ack, written) = oneshot::channel();
        let packet = Packet::new(&value, &self.shared.outgoing, Some((self.token, ack)))?;
        self.shared
            .lock()
            .send(self.token, &value, local, wire_id, packet)?;
        drop(value);
        written.await.map_err(|_| closed())?
    }

    pub(crate) async fn recv(&mut self) -> io::Result<Value> {
        let frame = self.inbox.recv().await;
        let table = self.shared.lock();
        match table.failure {
            // Preserve partial output accepted before physical disconnect.
            Some(ErrorKind::UnexpectedEof) if frame.is_some() => {}
            Some(error) => return Err(error.into()),
            None if !table.active(self.token) => return Err(closed()),
            None => {}
        }
        frame.map(|f| f.value).ok_or_else(closed)
    }
}

impl Drop for Route {
    fn drop(&mut self) {
        self.shared.retire(self.token);
    }
}
