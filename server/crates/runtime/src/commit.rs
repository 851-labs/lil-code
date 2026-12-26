//! A local write returns its response and any actions that depend on commit.
//! If encoding or storage fails, dropping the actions cancels prepared work.
//! Filesystem and other host writes need their own retry safeguards.

mod host;

pub(crate) use host::HostWrite;

use crate::{
    App, Change, Result,
    db::{Db, ReceiptKey},
    devices::remote::login,
    terminal,
    threads::PreparedTurn,
    worker::Job,
};
use miso_protocol::Receipt;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

#[must_use]
pub(crate) struct Pending<T> {
    response: T,
    change: Option<Change>,
    authority_changed: bool,
    effect: Option<Effect>,
}

impl<T> Pending<T> {
    pub(crate) fn new(response: T) -> Self {
        Self {
            response,
            change: None,
            authority_changed: false,
            effect: None,
        }
    }

    pub(crate) fn notify(mut self, change: Change) -> Self {
        self.change = Some(change);
        self
    }

    /// Forget idle capabilities only after an authority change commits.
    /// Pure UI refreshes and file updates should not retire agent sessions.
    pub(crate) fn authority_changed(mut self) -> Self {
        self.authority_changed = true;
        self
    }

    pub(crate) fn defer(mut self, effect: impl Into<Effect>) -> Self {
        self.effect = Some(effect.into());
        self
    }

    pub(crate) fn launch(self, job: Box<Job>) -> Self {
        self.notify(Change::thread(&job.thread))
            .defer(Effect::Launch(job))
    }
}

impl<T: Serialize> Pending<T> {
    pub(crate) fn encode(self) -> Result<Pending<Value>> {
        Ok(Pending {
            response: serde_json::to_value(self.response)?,
            change: self.change,
            authority_changed: self.authority_changed,
            effect: self.effect,
        })
    }
}

impl PreparedTurn {
    pub(crate) fn pending(self) -> Pending<Receipt> {
        Pending::new(self.receipt).launch(self.job)
    }
}

/// Hold the profile lock through publication. A worker must be registered
/// before a cancellation can acquire the lock and observe the new turn.
pub(crate) fn apply(
    app: &Arc<App>,
    db: &Db,
    key: &ReceiptKey<'_>,
    write: impl FnOnce() -> Result<Pending<Value>>,
) -> Result<Value> {
    let tx = db.transaction()?;
    let Pending {
        response,
        change,
        authority_changed,
        effect,
    } = write()?;
    key.insert(db, &response)?;
    tx.commit()?;
    if authority_changed {
        app.sessions.invalidate();
    }
    if let Some(effect) = effect {
        effect.run(app);
    }
    if let Some(change) = change {
        app.notify(change);
    }
    Ok(response)
}

pub(crate) enum Effect {
    Login(Box<login::Action>),
    Launch(Box<Job>),
    Cancel(Vec<String>),
    CloseMessage(String),
    Scheduler(String),
    Terminal(Box<terminal::Effect>),
}

impl From<terminal::Effect> for Effect {
    fn from(effect: terminal::Effect) -> Self {
        Self::Terminal(Box::new(effect))
    }
}

impl From<login::Action> for Effect {
    fn from(action: login::Action) -> Self {
        Self::Login(Box::new(action))
    }
}

impl Effect {
    fn run(self, app: &Arc<App>) {
        match self {
            Self::Login(action) => action.run(app),
            Self::Launch(job) => app.launch(*job),
            Self::Terminal(effect) => effect.run(app),
            Self::Scheduler(generation) => app.start_scheduler(generation),
            Self::CloseMessage(id) => app.live.forget(&id),
            Self::Cancel(ids) => {
                for id in ids {
                    app.stop(&id)
                }
            }
        }
    }
}
