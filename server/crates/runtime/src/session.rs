//! In-process access to the same commands and grants used by the HTTP server.
//! Only a runtime handle owns the profile lifetime. A subscription cannot
//! accidentally keep the profile open after the last handle is dropped.

use crate::journal::{Frame, Next, Position};
use crate::{App, Change, Error, Result, api};
use miso_protocol::{Grant, Refresh, TextDelta};
use serde_json::Value;
use std::sync::{Arc, Weak};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    task::spawn_blocking,
};
use tokio_util::sync::{CancellationToken, DropGuard};

/// A running profile. Cloning this handle shares its workers and storage.
#[derive(Clone)]
pub struct Runtime {
    app: Arc<App>,
    _lifetime: Arc<DropGuard>,
}

impl Runtime {
    pub(crate) fn new(app: Arc<App>) -> Self {
        Self {
            _lifetime: Arc::new(app.shutdown.clone().drop_guard()),
            app,
        }
    }

    /// Authenticate the caller and execute one v1 command. Keep the same
    /// request ID when retrying a mutation whose result was lost.
    pub async fn call(&self, token: &str, method: &str, input: Value) -> Result<Value> {
        if !input.is_object() {
            return Err(Error::invalid("Expected a JSON object"));
        }
        let hash = *blake3::hash(token.as_bytes()).as_bytes();
        if method == "subagent.wait" {
            return self.app.wait_for_subagents(hash, input).await;
        }
        let app = self.app.clone();
        let method = method.to_owned();
        spawn_blocking(move || app.execute(hash, &method, input))
            .await
            .map_err(|_| Error::internal())?
    }

    /// Subscribe before reading a snapshot to avoid losing an update between
    /// the first read and registration. Reconnects start a fresh subscription.
    pub async fn subscribe(&self, token: &str) -> Result<Subscription> {
        let events = self.app.bus.subscribe();
        Ok(Subscription {
            reader: Reader::new(&self.app, token).await?,
            events,
        })
    }

    /// Follow a workspace.read or thread.read cursor. Resume only from the
    /// last frame with an ID. A reset requires a fresh snapshot.
    pub async fn changes(&self, token: &str, after: &str) -> Result<Changes> {
        let wake = self.app.journal.subscribe();
        let reader = Reader::new(&self.app, token).await?;
        Ok(Changes {
            reader,
            wake,
            position: Some(self.app.journal.position(after)),
        })
    }
}

/// Replay and then follow whole commits without retaining the profile.
pub struct Changes {
    reader: Reader,
    wake: tokio::sync::watch::Receiver<()>,
    position: Option<Position>,
}

impl Changes {
    /// Wait for the next permitted frame. A reset, revocation or shutdown
    /// closes this subscription.
    pub async fn next(&mut self) -> Option<Frame> {
        loop {
            let mut position = self.position?;
            let next = {
                let app = self.reader.current().await?;
                let next = app.journal.next(&mut position, &self.reader.grant);
                // A revocation that raced the scan also fences queued frames.
                if self.reader.generation != app.journal.generation() {
                    continue;
                }
                self.position = Some(position);
                next
            };
            match next {
                Next::Event(frame) => return Some(frame),
                Next::Reset => {
                    self.position = None;
                    return Some(Frame {
                        name: "reset",
                        data: r#"{"type":"reset"}"#.into(),
                        id: None,
                    });
                }
                Next::Wait => tokio::select! {
                    biased;
                    _ = self.reader.shutdown.cancelled() => return None,
                    changed = self.wake.changed() => changed.ok()?,
                },
            }
        }
    }
}

/// What a client that follows live text receives, in order.
pub enum Update {
    /// Read the affected snapshots again.
    Changed(Refresh),
    /// Append this text to a running message. No reread is needed.
    Text(TextDelta),
}

/// Change hints scoped to a single authenticated client. Re-read the affected
/// snapshots after each hint. A missing project ID means refresh all visible state.
pub struct Subscription {
    reader: Reader,
    events: Receiver<Change>,
}

struct Reader {
    app: Weak<App>,
    shutdown: CancellationToken,
    hash: [u8; 32],
    grant: Grant,
    generation: u64,
}

impl Reader {
    async fn new(app: &Arc<App>, token: &str) -> Result<Self> {
        let hash = *blake3::hash(token.as_bytes()).as_bytes();
        let (grant, generation) = reader(app.clone(), hash).await?;
        Ok(Self {
            app: Arc::downgrade(app),
            shutdown: app.shutdown.clone(),
            hash,
            grant,
            generation,
        })
    }

    async fn current(&mut self) -> Option<Arc<App>> {
        let app = self.app.upgrade()?;
        while self.generation != app.journal.generation() {
            (self.grant, self.generation) = reader(app.clone(), self.hash).await.ok()?;
        }
        (!self.shutdown.is_cancelled()).then_some(app)
    }
}

async fn reader(app: Arc<App>, hash: [u8; 32]) -> Result<(Grant, u64)> {
    spawn_blocking(move || {
        let db = app.lock()?;
        let grant = api::authenticate(&db, &app.owner, &hash)?;
        if !grant.allows("read") {
            return Err(Error::forbidden());
        }
        Ok((grant, app.journal.generation()))
    })
    .await
    .map_err(|_| Error::internal())?
}

impl Subscription {
    /// Wait for an authorized change. Revocation and shutdown end the stream.
    pub async fn recv(&mut self) -> Option<Refresh> {
        self.receive().await.map(|(refresh, _)| refresh)
    }

    /// Like [`Self::recv`], but new text arrives as itself instead of a hint.
    pub async fn next(&mut self) -> Option<Update> {
        let (refresh, text) = self.receive().await?;
        Some(match text {
            Some(delta) => Update::Text(Arc::unwrap_or_clone(delta)),
            None => Update::Changed(refresh),
        })
    }

    async fn receive(&mut self) -> Option<(Refresh, Option<Arc<TextDelta>>)> {
        loop {
            let event = tokio::select! {
                biased;
                _ = self.reader.shutdown.cancelled() => return None,
                event = self.events.recv() => event,
            };
            self.reader.current().await?;
            let grant = &self.reader.grant;
            let (project_id, text) = match event {
                Ok(Change::Project(id)) if grant.permits(&id) => (Some(id), None),
                Ok(Change::Thread {
                    project,
                    account,
                    text,
                }) if grant.permits_thread(project.as_deref(), account.as_deref()) => {
                    (project, text)
                }
                Ok(Change::Sidebar) if grant.unrestricted() => (None, None),
                Ok(Change::Refresh) | Err(RecvError::Lagged(_)) => (None, None),
                Err(RecvError::Closed) => return None,
                _ => continue,
            };
            return Some((Refresh { project_id }, text));
        }
    }
}
