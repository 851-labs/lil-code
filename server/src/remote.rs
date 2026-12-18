//! Owner-to-owner operations over a single authenticated device connection.
//! The sending profile reserves a fingerprint, never an executable queue.
//! Only the execution owner stores the receipt, atomically with the change.
use crate::{
    App,
    db::Db,
    devices,
    error::{Error, Result},
    threads,
};
use axum::http::StatusCode;
use lil_code_protocol::{Ack, Cancel, Grant, Receipt, StartThread, StartTurn};
use serde::{Deserialize, Serialize};
use serde_json::{Value, to_value};
use std::sync::{Arc, MutexGuard};

/// The only operations peers may send. No bearer, method string, client grant,
/// execution path, or arbitrary destination is accepted from the network.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) enum Command {
    Thread(StartThread),
    Turn(StartTurn),
    Cancel(Cancel),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Packet {
    owner: String,
    roster: String,
    command: Command,
}

// Only transmit a machine-readable error code. Never echo a provider's message.
pub(crate) type Reply = std::result::Result<Value, String>;

pub(crate) fn unavailable() -> Error {
    Error(
        StatusCode::SERVICE_UNAVAILABLE,
        "owner_unavailable",
        "Could not confirm the command with its owner. Retry with the same input",
    )
}

fn stale_group() -> Error {
    Error::conflict("stale_group", "Refresh group membership")
}

fn rejected(code: String) -> Error {
    match code.as_str() {
        "forbidden" => Error::forbidden(),
        "stale_group" => stale_group(),
        "stale_approval" => threads::stale(),
        "busy" => threads::busy(),
        "not_found" => Error::missing(),
        "invalid_params" => Error::invalid("The owner rejected these parameters"),
        "internal" => Error::internal(),
        "stopping" => unavailable(),
        code => {
            let code = match code {
                "stale_turn" => "stale_turn",
                "wrong_owner" => "wrong_owner",
                "request_conflict" => "request_conflict",
                "checkout_unavailable" => "checkout_unavailable",
                "untrusted" => "untrusted",
                "agent_unavailable" => "agent_unavailable",
                "account_mismatch" => "account_mismatch",
                "reauth_required" => "reauth_required",
                "resume_unavailable" => "resume_unavailable",
                "clock_exhausted" => "clock_exhausted",
                _ => return unavailable(),
            };
            Error::conflict(code, "The execution owner rejected the command")
        }
    }
}

// A valid device signature establishes identity, not the shape of a response.
// A mismatched result could otherwise show an action for the wrong thread.
enum Expected {
    Start(Option<String>),
    Ack,
}

impl Expected {
    fn verify(self, value: Value) -> Result<Value> {
        match self {
            Self::Start(thread) => {
                let reply: Receipt = serde_json::from_value(value).map_err(|_| unavailable())?;
                if thread.is_some_and(|id| id != reply.thread_id) {
                    return Err(unavailable());
                }
                Ok(to_value(reply)?)
            }
            Self::Ack => {
                let reply: Ack = serde_json::from_value(value).map_err(|_| unavailable())?;
                if !reply.ok {
                    return Err(unavailable());
                }
                Ok(to_value(reply)?)
            }
        }
    }
}

impl App {
    /// Runs on the HTTP blocking pool. Never hold the profile lock across I/O.
    pub(crate) fn forward(
        self: &Arc<Self>,
        db: MutexGuard<'_, Db>,
        (owner, command): (String, Command),
        reservation: Option<(&str, &[u8; 32])>,
    ) -> Result<Value> {
        if owner == db.id() {
            return Err(Error::invalid("Choose a different paired device"));
        }
        let (address, roster) = devices::route(&db, &owner)?;
        if let Some((request, fingerprint)) = reservation {
            db.remember("forwarded", request, fingerprint)?;
        }
        drop(db);
        let expected = match &command {
            Command::Thread(_) => Expected::Start(None),
            Command::Turn(input) => Expected::Start(Some(input.thread_id.clone())),
            Command::Cancel(_) => Expected::Ack,
        };
        let packet = Packet {
            owner: owner.clone(),
            roster: roster.clone(),
            command,
        };
        let result =
            tokio::runtime::Handle::current().block_on(self.send_remote(&owner, address, packet));
        // Revocation or another roster change can race the round trip. Even a
        // successful response is unusable until the local membership is checked.
        let db = self.lock()?;
        if devices::route(&db, &owner)? != (address, roster) {
            return Err(stale_group());
        }
        drop(db);
        expected.verify(result?.map_err(rejected)?)
    }

    /// Called on the QUIC blocking pool. The sender comes exclusively from
    /// remote_id(), never from a caller-controlled field or an API token.
    pub(crate) fn receive_remote(self: &Arc<Self>, peer: &str, packet: Packet) -> Result<Value> {
        let db = self.lock()?;
        if self.shutdown.is_cancelled() {
            return Err(unavailable());
        }
        if peer == db.id() || packet.owner != db.id() {
            return Err(Error::forbidden());
        }
        if devices::route(&db, peer)?.1 != packet.roster {
            return Err(stale_group());
        }
        let (name, params) = match packet.command {
            Command::Thread(input) => ("thread.start", to_value(input)?),
            Command::Turn(input) => ("turn.start", to_value(input)?),
            Command::Cancel(input) => ("turn.cancel", to_value(input)?),
        };
        // The device identity namespaces retries independently of the local
        // owner and issued clients. There is no administrative or relay grant.
        let grant = Grant {
            client_id: format!("device:{peer}"),
            scopes: vec!["run".into(), "pairedRun".into()],
            project_id: None,
            account_id: None,
        };
        self.dispatch(db, grant, name, params)
    }
}
