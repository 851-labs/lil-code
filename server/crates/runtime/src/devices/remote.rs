//! Owner-to-owner operations over a single authenticated device connection.
//! The execution owner stores turn receipts atomically with their changes.
//! Sign-in receipts identify transient attempts on the initiating device.
pub(crate) mod login;

use crate::{
    App,
    db::{Db, ReceiptKey},
    devices,
    error::{Error, Kind, Result},
    threads,
};
use miso_protocol::{
    Ack, Approval, Cancel, Grant, ListApprovals, LiveApprovals, Receipt, Respond, StartThread,
    StartTurn, Thread,
};
use miso_store::kinds;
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
    List(ListApprovals),
    Respond(Respond),
    Login(login::Request),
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
    Error::new(
        Kind::Unavailable,
        "owner_unavailable",
        "Could not confirm the command. Retry from the same controller with the same input. \
         Keep the same requestId for writes.",
    )
}

fn stale_group() -> Error {
    Error::conflict(
        "stale_group",
        "Membership changed and the command may have run. Wait for device sync, then retry \
         from the same controller with the same input. Keep the same requestId for writes.",
    )
}

fn rejected(code: String) -> Error {
    const CONFLICTS: &[&str] = &[
        "stale_turn",
        "wrong_owner",
        "request_conflict",
        "queue_paused",
        "history_only",
        "single_turn",
        "checkout_unavailable",
        "untrusted",
        "agent_unavailable",
        "account_mismatch",
        "reauth_required",
        "resume_unavailable",
        "clock_exhausted",
    ];
    match code.as_str() {
        "forbidden" => Error::forbidden(),
        "stale_group" => stale_group(),
        "stale_approval" => threads::stale(),
        "busy" => threads::busy(),
        "not_found" => Error::missing(),
        "invalid_params" => Error::invalid("The owner rejected these parameters"),
        "internal" => Error::internal(),
        "stopping" => unavailable(),
        _ => CONFLICTS
            .iter()
            .find(|&&known| known == code)
            .map(|known| Error::conflict(known, "The execution owner rejected the command"))
            .unwrap_or_else(unavailable),
    }
}

// A valid device signature establishes identity, not the shape of a response.
// A mismatched result could otherwise show an action for the wrong thread.
enum Expected {
    Start(Option<String>),
    Ack,
    List(String),
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && !id.chars().any(char::is_control)
}

fn nonblank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

// Check the actual preview without resolving paths on the controller.
// Codex supplies a patch per file. OpenCode supplies the before/after text,
// including a null oldText for a new file and an empty string for a clear.
fn file_preview(change: &Value) -> bool {
    if !nonblank(&change["path"]) {
        return false;
    }
    if change["type"] == "diff" {
        return matches!(change.get("oldText"), Some(Value::Null | Value::String(_)))
            && change["newText"].is_string();
    }
    matches!(
        change["kind"]["type"].as_str(),
        Some("add" | "update" | "delete")
    ) && change["diff"].is_string()
}

fn action_preview(action: &Value) -> bool {
    match action["kind"].as_str() {
        Some("command") => nonblank(&action["cwd"]) && nonblank(&action["command"]),
        Some("fileChange") => {
            nonblank(&action["cwd"])
                && action["changes"]
                    .as_array()
                    .is_some_and(|changes| !changes.is_empty() && changes.iter().all(file_preview))
        }
        Some(kind) => valid_id(kind),
        None => false,
    }
}

fn one_time_action(approval: &Approval, thread: &str) -> bool {
    approval.thread_id == thread
        && valid_id(&approval.thread_id)
        && valid_id(&approval.turn_id)
        && valid_id(&approval.approval_id)
        && valid_id(&approval.agent)
        && !approval.cwd.trim().is_empty()
        && action_preview(&approval.action)
        && approval
            .action
            .get("scope")
            .is_none_or(|scope| scope == "once")
        && approval.scope == "once"
        && (approval.choices == ["allowOnce", "deny"] || approval.choices == ["deny", "allowOnce"])
}

impl Expected {
    // Give the controller a useful next step without forwarding messages
    // from the peer or disclosing which account is signed in there.
    fn rejection(&self, code: String) -> Error {
        match (self, code.as_str()) {
            (Self::Start(_), "reauth_required") => Error::conflict(
                "reauth_required",
                "Reconnect the account on the execution machine. For a fresh Linux \
                 subscription, use remote.login.start from this device.",
            ),
            (Self::Start(_), "agent_unavailable") => Error::conflict(
                "agent_unavailable",
                "This agent is unavailable on the other machine. Check agent.inspect there.",
            ),
            (Self::Start(_), "network_disabled") => Error::conflict(
                "network_disabled",
                "Provider networking is disabled on the execution machine.",
            ),
            (Self::Start(_), "forbidden") => Error::new(
                Kind::Forbidden,
                "forbidden",
                "The other machine denied this turn. Check pairing and permissions there.",
            ),
            _ => rejected(code),
        }
    }

    fn verify(self, owner: &str, value: Value) -> Result<Value> {
        match self {
            Self::Start(thread) => {
                let reply: Receipt = serde_json::from_value(value).map_err(|_| unavailable())?;
                if !valid_id(&reply.thread_id)
                    || !valid_id(&reply.turn_id)
                    || thread.is_some_and(|id| id != reply.thread_id)
                {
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
            Self::List(thread) => {
                let reply: LiveApprovals =
                    serde_json::from_value(value).map_err(|_| unavailable())?;
                if reply.owner_id != owner
                    || reply.pending.len() > 1
                    || reply
                        .pending
                        .iter()
                        .any(|action| !one_time_action(action, &thread))
                {
                    return Err(unavailable());
                }
                if reply.pending.iter().any(|a| a.expires_at <= crate::now()) {
                    return Err(threads::stale());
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
        reservation: Option<&ReceiptKey<'_>>,
    ) -> Result<Value> {
        if owner == db.id() {
            return Err(Error::invalid("Choose a different paired device"));
        }
        let (address, roster) = devices::route(&db, &owner)?;
        if let Some(key) = reservation {
            db.write_local(kinds::FORWARDED, &key.request, key.fingerprint.as_bytes())?;
        }
        drop(db);
        let expected = match &command {
            Command::Thread(_) => Expected::Start(None),
            Command::Turn(input) => Expected::Start(Some(input.thread_id.clone())),
            Command::Cancel(_) | Command::Respond(_) => Expected::Ack,
            Command::List(input) => Expected::List(input.thread_id.clone()),
            Command::Login(_) => return Err(Error::forbidden()),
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
        let reply = result?.map_err(|code| expected.rejection(code))?;
        expected.verify(&owner, reply)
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
            Command::Respond(input) => ("approval.respond", to_value(input)?),
            Command::List(input) => return Ok(to_value(live(&db, input)?)?),
            Command::Login(request) => {
                return login::receive(self, db, peer, packet.roster, request);
            }
        };
        // The device identity namespaces retries independently of the local
        // owner and issued clients. There is no administrative or relay grant.
        let grant = Grant {
            client_id: format!("device:{peer}"),
            scopes: vec!["run".into(), "approve".into(), "pairedRun".into()],
            project_id: None,
            account_id: None,
        };
        self.dispatch(db, grant, name, params)
    }
}

fn live(db: &Db, input: ListApprovals) -> Result<LiveApprovals> {
    let thread: Thread = db.read(kinds::THREAD, &input.thread_id)?;
    threads::require_owner(db, &thread)?;
    let pending = threads::pending(db, &thread)?.into_iter().collect();
    Ok(LiveApprovals {
        owner_id: db.id(),
        pending,
    })
}

#[cfg(test)]
mod tests;
