//! A sign-in lives only on its two endpoints. Initial HTTP writes have
//! ordinary idempotent receipts, but challenges and answers only flow over
//! the live authenticated device connection. Nothing enters replication.
mod controller;
#[cfg(target_os = "linux")]
mod host;

pub(crate) use controller::{Action, cancel, read, start};

use crate::{App, Error, Result, accounts, db::Db, devices};
use lil_code_agents::login::{Agent, Answer, Error as LoginError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    net::SocketAddr,
    sync::{Arc, MutexGuard},
    time::Duration,
};

const TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct Registry {
    controller: controller::Sessions,
    #[cfg(target_os = "linux")]
    host: host::Sessions,
}

impl Registry {
    pub(crate) fn busy(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.host.busy() {
            return true;
        }
        self.controller.busy()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    login_id: String,
    account_id: String,
    agent: Agent,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    key: Key,
    operation: Operation,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Operation {
    Begin,
    Complete(Answer),
    Cancel,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    key: Key,
    outcome: Outcome,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Outcome {
    Browser(String),
    Connected,
    Cancelled,
}

/// The other device's authenticated identity and the exact roster in which
/// we met. Never accept either from an HTTP client or a peer's inner request.
#[derive(Clone, PartialEq, Eq)]
struct Pin {
    peer: String,
    roster: String,
    key: Key,
}

fn provider(db: &Db, id: &str) -> Result<Agent> {
    let agent = accounts::agent(db, id)?;
    if accounts::auth(db, id)? != lil_code_protocol::AccountAuth::Subscription {
        return Err(mismatch());
    }
    match agent.as_str() {
        "codex" => Ok(Agent::Codex),
        "claude" => Ok(Agent::Claude),
        _ => Err(mismatch()),
    }
}

fn mismatch() -> Error {
    Error::conflict(
        "account_mismatch",
        "Choose a Codex or Claude Code account without an API key",
    )
}

fn failure(error: LoginError) -> Error {
    let code = match error {
        LoginError::Unavailable => "login_unavailable",
        LoginError::Occupied => "login_in_use",
        LoginError::Busy => "login_busy",
        LoginError::Unsupported => "login_unsupported",
        LoginError::PortBusy => "login_port_busy",
        LoginError::Declined => "login_declined",
        LoginError::Failed => "login_failed",
    };
    Error::conflict(code, "Could not authorize the remote CLI")
}

fn expired() -> Error {
    Error::conflict("login_expired", "Start a new sign-in")
}

fn cancelled() -> Error {
    Error::conflict("login_cancelled", "Sign-in cancelled")
}

impl Pin {
    fn check(&self, db: &Db) -> Result<SocketAddr> {
        let (address, roster) = devices::route(db, &self.peer)?;
        if roster != self.roster {
            return Err(super::stale_group());
        }
        if provider(db, &self.key.account_id)? != self.key.agent {
            return Err(mismatch());
        }
        Ok(address)
    }

    // The commit and each live exchange recheck the pin independently. This
    // watchdog also closes idle browser listeners and abandons waiting CLIs.
    async fn invalidated(&self, app: &App) -> Error {
        let deadline = tokio::time::sleep(TTL);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                _ = &mut deadline => return expired(),
                _ = app.shutdown.cancelled() => return cancelled(),
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    match app.try_lock() {
                        Ok(Some(db)) => if let Err(error) = self.check(&db) {
                            return error;
                        },
                        Ok(None) => {}
                        Err(error) => return error,
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use host::receive;

#[cfg(not(target_os = "linux"))]
pub(crate) fn receive(
    _app: &Arc<App>,
    _db: MutexGuard<'_, Db>,
    _peer: &str,
    _roster: String,
    _request: Request,
) -> Result<Value> {
    Err(failure(LoginError::Unsupported))
}

#[cfg(test)]
mod tests;
