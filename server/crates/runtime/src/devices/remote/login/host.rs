//! Linux owns both the OAuth exchange and the native sign-in. A slot is
//! reserved under the same profile lock used by idle shutdown. Waiting for
//! the user holds neither that lock nor a device connection.

use super::{
    App, Arc, Db, Error, MutexGuard, Operation, Outcome, Pin, Request, Response, Result, Value,
    accounts, cancelled, expired, failure,
};
use crate::Change;
use lil_code_agents::login::{Answer, Session, Verified};
use lil_code_protocol::BindAccount;
use std::sync::Mutex;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

struct Finish {
    answer: Answer,
    reply: oneshot::Sender<Result<Outcome>>,
}

struct Slot {
    pin: Pin,
    cancel: CancellationToken,
    finish: Option<oneshot::Sender<Finish>>,
    cancelled: Option<oneshot::Sender<Result<Outcome>>>,
}

#[derive(Default)]
pub(super) struct Sessions(Mutex<Vec<Slot>>);

impl Sessions {
    pub(super) fn busy(&self) -> bool {
        !self.0.lock().is_ok_and(|slots| slots.is_empty())
    }

    fn reserve(&self, slot: Slot) -> Result<()> {
        let mut slots = self.0.lock().map_err(|_| Error::internal())?;
        if slots.iter().any(|s| {
            s.pin.key.agent == slot.pin.key.agent || s.pin.key.login_id == slot.pin.key.login_id
        }) {
            return Err(Error::conflict(
                "login_busy",
                "A sign-in is already running",
            ));
        }
        slots.push(slot);
        Ok(())
    }

    fn complete(&self, pin: &Pin, finish: Finish) -> Result<()> {
        self.with(pin, |slot| {
            if slot.cancel.is_cancelled() {
                return Err(cancelled());
            }
            let send = slot.finish.take().ok_or_else(expired)?;
            send.send(finish).map_err(|_| expired())
        })
    }

    fn cancel(&self, pin: &Pin, reply: oneshot::Sender<Result<Outcome>>) -> Result<()> {
        self.with(pin, |slot| {
            if slot.finish.is_none() || slot.cancel.is_cancelled() {
                return Err(expired());
            }
            slot.cancelled = Some(reply);
            slot.cancel.cancel();
            Ok(())
        })
    }

    fn release(&self, pin: &Pin) {
        // A caller can immediately start a new attempt after cancellation.
        // Acknowledge only once the sandbox and the reservation are gone.
        if let Ok(mut slots) = self.0.lock()
            && let Some(index) = slots.iter().position(|s| &s.pin == pin)
        {
            let slot = slots.swap_remove(index);
            if let Some(reply) = slot.cancelled {
                let _ = reply.send(Ok(Outcome::Cancelled));
            }
        }
    }

    fn with<T>(&self, pin: &Pin, f: impl FnOnce(&mut Slot) -> Result<T>) -> Result<T> {
        let mut slots = self.0.lock().map_err(|_| Error::internal())?;
        f(slots
            .iter_mut()
            .find(|s| &s.pin == pin)
            .ok_or_else(expired)?)
    }
}

/// Called only on the Iroh blocking pool, after authenticating membership,
/// sender, destination and roster. Never accept an executable or URL here.
pub(crate) fn receive(
    app: &Arc<App>,
    db: MutexGuard<'_, Db>,
    peer: &str,
    roster: String,
    request: Request,
) -> Result<Value> {
    let pin = Pin {
        peer: peer.to_owned(),
        roster,
        key: request.key,
    };
    if uuid::Uuid::try_parse(&pin.key.login_id).is_err() {
        return Err(Error::invalid("Invalid login ID"));
    }
    let sessions = &app.logins.host;
    let (reply, waiting) = oneshot::channel();
    match request.operation {
        Operation::Begin => {
            pin.available(&db)?;
            let (finish, receiver) = oneshot::channel();
            let cancel = app.shutdown.child_token();
            sessions.reserve(Slot {
                pin: pin.clone(),
                cancel: cancel.clone(),
                finish: Some(finish),
                cancelled: None,
            })?;
            let task = pin.clone();
            let app = Arc::clone(app);
            tokio::spawn(async move {
                task.run(&app, cancel, reply, receiver).await;
                app.logins.host.release(&task);
            });
        }
        Operation::Complete(answer) => {
            pin.available(&db)?;
            sessions.complete(&pin, Finish { answer, reply })?;
        }
        Operation::Cancel => sessions.cancel(&pin, reply)?,
    }
    drop(db);
    let outcome = waiting.blocking_recv().map_err(|_| expired())??;
    Ok(serde_json::to_value(Response {
        key: pin.key,
        outcome,
    })?)
}

impl Pin {
    fn available(&self, db: &Db) -> Result<()> {
        self.check(db)?;
        accounts::check_binding(db, &self.key.account_id, self.key.agent.name())
    }

    async fn run(
        &self,
        app: &App,
        cancel: CancellationToken,
        ready: oneshot::Sender<Result<Outcome>>,
        receiver: oneshot::Receiver<Finish>,
    ) {
        let invalid = self.invalidated(app);
        tokio::pin!(invalid);
        let session = tokio::select! {
            _ = cancel.cancelled() => return,
            _ = &mut invalid => return,
            result = Session::begin(self.key.agent, &app.providers) => match result {
                Ok(session) => session,
                Err(error) => {
                    let _ = ready.send(Err(failure(error)));
                    return;
                }
            },
        };
        let launch = Outcome::Browser(session.browser_request().to_owned());
        if ready.send(Ok(launch)).is_err() {
            return;
        }
        let finish = tokio::select! {
            _ = cancel.cancelled() => None,
            _ = &mut invalid => None,
            result = receiver => result.ok(),
        };
        let Some(finish) = finish else {
            session.cancel().await;
            return;
        };
        let verified = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(cancelled()),
            error = &mut invalid => Err(error),
            result = session.finish(finish.answer) => result.map_err(failure),
        };
        let result = verified.and_then(|login| self.install(app, login));
        let _ = finish.reply.send(result);
    }

    fn install(&self, app: &App, login: Verified) -> Result<Outcome> {
        let db = app.lock()?;
        if app.shutdown.is_cancelled() {
            return Err(cancelled());
        }
        self.available(&db)?;
        let tx = db.transaction()?;
        let _binding = accounts::bind_account(
            &db,
            BindAccount {
                request_id: self.key.login_id.clone(),
                account_id: self.key.account_id.clone(),
                connected: true,
            },
        )?;
        let installed = login.install().map_err(failure)?;
        tx.commit()?;
        installed.commit();
        app.sessions.invalidate();
        app.notify(Change::Refresh);
        Ok(Outcome::Connected)
    }
}

#[cfg(test)]
mod tests;
