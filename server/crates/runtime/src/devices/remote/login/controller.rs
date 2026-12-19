//! The initiating owner's short-lived view. Keep the launch capability out
//! of SQLite even if a caller retries the initial write after a restart.

use super::{
    Key, Operation, Outcome, Pin, Request, Response, cancelled, expired, failure, provider,
};
use crate::{
    App, Error, Result,
    commit::Pending,
    db::Db,
    devices::{
        self,
        remote::{self, Command, Packet},
    },
    uid,
};
use lil_code_agents::login::{Agent, Browser, Error as LoginError};
use lil_code_protocol::{Ack, CancelLogin, LoginId, LoginState as State, LoginStatus, StartLogin};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

struct Entry {
    pin: Pin,
    status: LoginStatus,
    cancel: CancellationToken,
}

impl Entry {
    fn active(&self) -> bool {
        matches!(
            self.status.state,
            State::Starting | State::Waiting | State::Verifying
        )
    }

    fn finish(&mut self, result: Result<()>) {
        self.status.launch_url = None;
        self.status.state = match result {
            Ok(()) => State::Connected,
            Err(e) if e.code == "login_cancelled" => State::Cancelled,
            Err(e) if e.code == "login_expired" => State::Expired,
            Err(e) => {
                self.status.error = Some(e.code.to_owned());
                State::Failed
            }
        };
    }
}

#[derive(Default)]
pub(super) struct Sessions(Mutex<VecDeque<Entry>>);

impl Sessions {
    fn lock(&self) -> Result<MutexGuard<'_, VecDeque<Entry>>> {
        self.0.lock().map_err(|_| Error::internal())
    }

    pub(super) fn busy(&self) -> bool {
        !self
            .lock()
            .is_ok_and(|entries| !entries.iter().any(Entry::active))
    }

    fn add(&self, entry: Entry) -> Result<()> {
        let mut entries = self.lock()?;
        // At most two active flows, one per provider. Old receipts remain
        // replayable but cannot resurrect an evicted browser request.
        if entries.len() >= 16
            && let Some(index) = entries.iter().position(|e| !e.active())
        {
            entries.remove(index);
        }
        entries.push_back(entry);
        Ok(())
    }

    fn with<T>(&self, id: &str, f: impl FnOnce(&mut Entry) -> Result<T>) -> Result<T> {
        let mut entries = self.lock()?;
        f(entries
            .iter_mut()
            .find(|e| e.status.login_id == id)
            .ok_or_else(expired)?)
    }
}

pub(crate) fn start(app: &App, db: &Db, input: StartLogin) -> Result<Pending<LoginId>> {
    app.transport()?;
    if input.owner_id == db.id() {
        return Err(Error::invalid("Select a different paired Linux owner"));
    }
    let (_, roster) = devices::route(db, &input.owner_id)?;
    let agent = provider(db, &input.account_id)?;
    let name = accounts_agent(agent);
    if app
        .logins
        .controller
        .lock()?
        .iter()
        .any(|e| e.active() && e.status.agent == name)
    {
        return Err(Error::conflict(
            "login_busy",
            "Finish the current sign-in first",
        ));
    }
    let login_id = uid();
    let pin = Pin {
        peer: input.owner_id,
        roster,
        key: Key {
            login_id: login_id.clone(),
            account_id: input.account_id,
            agent: name.into(),
        },
    };
    Ok(Pending::new(LoginId { login_id }).defer(Action(Effect::Begin(pin, agent))))
}

fn accounts_agent(agent: Agent) -> &'static str {
    match agent {
        Agent::Codex => "codex",
        Agent::Claude => "claude",
    }
}

pub(crate) fn read(app: &App, db: &Db, input: LoginId) -> Result<LoginStatus> {
    app.logins.controller.with(&input.login_id, |entry| {
        if entry.active() {
            entry.pin.check(db)?;
        }
        Ok(entry.status.clone())
    })
}

pub(crate) fn cancel(app: &App, input: CancelLogin) -> Result<Pending<Ack>> {
    let cancel = app.logins.controller.with(&input.login_id, |entry| {
        if !matches!(
            entry.status.state,
            State::Starting | State::Waiting | State::Cancelled
        ) {
            return Err(Error::conflict(
                "login_closed",
                "Sign-in can no longer be cancelled",
            ));
        }
        Ok(entry.cancel.clone())
    })?;
    Ok(Pending::new(Ack { ok: true }).defer(Action(Effect::Cancel(cancel))))
}

enum Effect {
    Begin(Pin, Agent),
    Cancel(CancellationToken),
}

pub(crate) struct Action(Effect);

impl Action {
    pub(crate) fn run(self, app: &Arc<App>) {
        match self.0 {
            Effect::Cancel(token) => token.cancel(),
            Effect::Begin(pin, agent) => {
                let token = app.shutdown.child_token();
                let entry = Entry {
                    status: LoginStatus {
                        login_id: pin.key.login_id.clone(),
                        owner_id: pin.peer.clone(),
                        account_id: pin.key.account_id.clone(),
                        agent: pin.key.agent.clone(),
                        state: State::Starting,
                        launch_url: None,
                        error: None,
                    },
                    cancel: token.clone(),
                    pin: pin.clone(),
                };
                if app.logins.controller.add(entry).is_err() {
                    return;
                }
                let app = Arc::clone(app);
                tokio::spawn(async move {
                    let result = pin.authorize(&app, agent, token).await;
                    let _ = app.logins.controller.with(&pin.key.login_id, |entry| {
                        entry.finish(result);
                        Ok(())
                    });
                });
            }
        }
    }
}

impl Pin {
    async fn exchange(&self, app: &App, operation: Operation) -> Result<Outcome> {
        let address = self.check(&*app.lock()?)?;
        let packet = Packet {
            owner: self.peer.clone(),
            roster: self.roster.clone(),
            command: Command::Login(Request {
                key: self.key.clone(),
                operation,
            }),
        };
        let result = app.send_remote(&self.peer, address, packet).await;
        self.check(&*app.lock()?)?;
        let reply = result?.map_err(rejected)?;
        let response: Response =
            serde_json::from_value(reply).map_err(|_| remote::unavailable())?;
        if response.key != self.key {
            return Err(remote::unavailable());
        }
        Ok(response.outcome)
    }

    async fn launch(&self, app: &App, agent: Agent) -> Result<Browser> {
        // Allow a just-created shared profile to reach the other device.
        // Retry only an explicit pre-execution account miss, never a timeout.
        for attempt in 0..=4 {
            match self.exchange(app, Operation::Begin).await {
                Ok(Outcome::Browser(url)) => {
                    return Browser::bind(agent, &url).await.map_err(failure);
                }
                Ok(_) => return Err(remote::unavailable()),
                Err(e) if e.code == "not_found" && attempt < 4 => {
                    tokio::time::sleep(Duration::from_millis(750)).await;
                }
                Err(e) => return Err(e),
            }
        }
        Err(remote::unavailable())
    }

    fn advance(&self, app: &App, state: State, url: Option<String>) -> Result<()> {
        // Serialize the point of no return with the cancel write's commit.
        let db = app.lock()?;
        self.check(&db)?;
        app.logins.controller.with(&self.key.login_id, |entry| {
            if entry.cancel.is_cancelled() {
                return Err(cancelled());
            }
            entry.status.state = state;
            entry.status.launch_url = url;
            Ok(())
        })
    }

    async fn authorize(&self, app: &App, agent: Agent, token: CancellationToken) -> Result<()> {
        let answer = tokio::select! {
            biased;
            _ = token.cancelled() => Err(cancelled()),
            error = self.invalidated(app) => Err(error),
            result = async {
                let browser = self.launch(app, agent).await?;
                self.advance(app, State::Waiting, Some(browser.launch_url()))?;
                let answer = browser.wait().await.map_err(failure)?;
                self.advance(app, State::Verifying, None)?;
                Ok(answer)
            } => result,
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(error) => {
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    self.exchange(app, Operation::Cancel),
                )
                .await;
                return Err(error);
            }
        };
        match self.exchange(app, Operation::Complete(answer)).await {
            Ok(Outcome::Connected) => Ok(()),
            Err(e) if e.code != "owner_unavailable" => Err(e),
            _ => Err(Error::conflict(
                "login_unconfirmed",
                "Could not confirm sign-in",
            )),
        }
    }
}

fn rejected(code: String) -> Error {
    match code.as_str() {
        "login_unavailable" => failure(LoginError::Unavailable),
        "login_unsupported" => failure(LoginError::Unsupported),
        "login_port_busy" => failure(LoginError::PortBusy),
        "login_in_use" => failure(LoginError::Occupied),
        "login_failed" => failure(LoginError::Failed),
        "login_expired" => expired(),
        "login_cancelled" => cancelled(),
        "login_busy" => Error::conflict("login_busy", "A sign-in is already running"),
        _ => remote::rejected(code),
    }
}
