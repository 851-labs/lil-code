//! Owner-to-owner operations over a single authenticated device connection.
//! The sending profile reserves a fingerprint, never an executable queue.
//! Only the execution owner stores the receipt, atomically with the change.
use crate::{
    App,
    db::{Db, ReceiptKey},
    devices,
    error::{Error, Kind, Result},
    threads,
};
use lil_code_protocol::{
    Ack, Cancel, Grant, ListApprovals, LiveApprovals, Receipt, Respond, StartThread, StartTurn,
    Thread,
};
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
        "Could not confirm the command with its owner. Retry with the same input",
    )
}

fn stale_group() -> Error {
    Error::conflict("stale_group", "Refresh group membership")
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

impl Expected {
    fn verify(self, owner: &str, value: Value) -> Result<Value> {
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
            Self::List(thread) => {
                let reply: LiveApprovals =
                    serde_json::from_value(value).map_err(|_| unavailable())?;
                if reply.owner_id != owner
                    || reply.pending.len() > 1
                    || reply
                        .pending
                        .iter()
                        .any(|a| a.thread_id != thread || a.scope != "once")
                {
                    return Err(unavailable());
                }
                if reply.pending.iter().any(|a| a.expires_at <= threads::now()) {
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
            db.remember("forwarded", &key.request, key.fingerprint.as_bytes())?;
        }
        drop(db);
        let expected = match &command {
            Command::Thread(_) => Expected::Start(None),
            Command::Turn(input) => Expected::Start(Some(input.thread_id.clone())),
            Command::Cancel(_) | Command::Respond(_) => Expected::Ack,
            Command::List(input) => Expected::List(input.thread_id.clone()),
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
        expected.verify(&owner, result?.map_err(rejected)?)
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
    let thread: Thread = db.get("thread", &input.thread_id)?;
    threads::require_owner(db, &thread)?;
    let pending = threads::pending(db, &thread)?.into_iter().collect();
    Ok(LiveApprovals {
        owner_id: db.id(),
        pending,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Providers, open, transport::Transport};
    use iroh::SecretKey;
    use serde_json::json;
    use std::{sync::Mutex, time::Duration};
    use tokio::time::timeout;

    #[test]
    fn preserve_known_turn_conflicts_without_reflecting_unknown_codes() {
        for code in ["queue_paused", "history_only", "single_turn"] {
            let error = rejected(code.to_owned());
            assert_eq!(error.kind, Kind::Conflict);
            assert_eq!(error.code, code);
        }
        assert_eq!(rejected("unknown".into()).code, "owner_unavailable");
    }

    #[test]
    fn strict_wire_rejects_admin_operations_and_impersonation() {
        for command in [
            json!({"Admin":{"method":"project.bind"}}),
            json!({"List":{"threadId":"t","clientId":"owner"}}),
            json!({"Respond":{"requestId":"a","threadId":"t","turnId":"u",
                "approvalId":"a","decision":"always"}}),
        ] {
            assert!(serde_json::from_value::<Command>(command).is_err());
        }
        assert!(
            serde_json::from_value::<Packet>(json!({
                "owner":"a","roster":"s","sender":"b","command":{"List":{"threadId":"t"}}
            }))
            .is_err()
        );
    }

    #[test]
    fn mismatched_or_expired_action_is_never_shown_as_live() {
        let mut reply = json!({"ownerId":"a","pending":[{
            "threadId":"t","turnId":"u","approvalId":"action","agent":"fake","cwd":"/project",
            "action":{},"scope":"once","choices":["allowOnce","deny"],"expiresAt":threads::now() + 60_000
        }]});
        let expected = || Expected::List("t".into());
        assert!(expected().verify("a", reply.clone()).is_ok());
        assert!(expected().verify("b", reply.clone()).is_err());
        assert!(
            Expected::List("wrong".into())
                .verify("a", reply.clone())
                .is_err()
        );
        reply["pending"][0]["expiresAt"] = json!(0);
        assert_eq!(
            expected().verify("a", reply).unwrap_err().code,
            "stale_approval"
        );
    }

    #[tokio::test]
    async fn an_expired_action_is_neither_listed_nor_answerable_on_its_owner() {
        let temp = tempfile::tempdir().unwrap();
        let (_router, _, control) = open(
            &temp.path().join("local"),
            "isolated expiry test",
            Providers::default(),
            None,
            false,
        )
        .await
        .unwrap();
        let app = control.0.upgrade().unwrap();
        let call = |name: &str, input| app.execute(app.owner, name, input).unwrap();
        let project = temp.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let p = call(
            "project.register",
            json!({"requestId":"p","path":project,"trusted":true}),
        );
        let turn = call(
            "thread.start",
            json!({"requestId":"s","projectId":p["projectId"],"agent":"fake","prompt":"ask"}),
        );
        let read = || call("thread.read", json!({"threadId":turn["threadId"]}));
        let mut action = timeout(Duration::from_secs(5), async {
            loop {
                let snapshot = read();
                if !snapshot["pending"][0].is_null() {
                    return snapshot["pending"][0].clone();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        // Simulate the interval after expiry but before the worker's next poll.
        action["expiresAt"] = json!(0);
        {
            let db = app.lock().unwrap();
            db.remember("approval", turn["turnId"].as_str().unwrap(), &action)
                .unwrap();
            let list = ListApprovals {
                thread_id: turn["threadId"].as_str().unwrap().to_owned(),
            };
            assert!(live(&db, list).unwrap().pending.is_empty());
        }
        assert_eq!(read()["pending"], json!([]));
        let answer = json!({
            "requestId": "reply",
            "threadId": turn["threadId"],
            "turnId": turn["turnId"],
            "approvalId": action["approvalId"],
            "decision": "allowOnce"
        });
        assert_eq!(
            app.execute(app.owner, "approval.respond", answer)
                .unwrap_err()
                .code,
            "stale_approval"
        );
        control.shutdown().await;
    }

    #[tokio::test]
    async fn reject_stale_roster_and_discard_a_reply_after_in_flight_revocation() {
        let temp = tempfile::tempdir().unwrap();
        let (router, _, control) = open(
            &temp.path().join("local"),
            "isolated profile fixture",
            Providers::default(),
            None,
            false,
        )
        .await
        .unwrap();
        let local = control.0.upgrade().unwrap();
        let invite = local
            .execute(local.owner, "device.invite", json!({"requestId":"one"}))
            .unwrap();
        let (id, addr) = (
            local.lock().unwrap().public_key(),
            local.net.as_ref().unwrap().address(),
        );
        let key = SecretKey::generate();
        let peer = key.public().to_string();
        let remote = Transport::bind(key, ([127, 0, 0, 1], 0).into())
            .await
            .unwrap();
        let secret = invite["code"].as_str().unwrap().rsplit(':').next().unwrap();
        let join = json!({"Join":{"secret":secret,"address":remote.address()}});
        remote
            .request(id, addr, serde_json::to_vec(&join).unwrap())
            .await
            .unwrap();
        let stale = json!({"Remote":{"owner":id.to_string(),"roster":"outdated","command":{"List":{"threadId":"t"}}}});
        let reply = remote
            .request(id, addr, serde_json::to_vec(&stale).unwrap())
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&reply).unwrap(),
            json!({"Remote":{"Err":"stale_group"}})
        );

        // Hold the response until after local revocation has committed.
        let (seen, mut received) = tokio::sync::mpsc::channel(1);
        let (release, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let limit = Duration::from_secs(5);
        let identity = peer.clone();
        let server = tokio::spawn(remote.clone().serve(move |_, bytes| {
            let request: Value = serde_json::from_slice(&bytes).ok()?;
            request.get("Remote")?;
            seen.try_send(()).ok()?;
            wait.lock().ok()?.recv_timeout(limit).ok()?;
            serde_json::to_vec(&json!({"Remote":{"Ok":{"ownerId":identity,"pending":[]}}})).ok()
        }));
        let client = local.clone();
        let input = json!({"ownerId":peer,"threadId":"t"});
        let result = tokio::task::spawn_blocking(move || {
            client.execute(client.owner, "remote.approval.list", input)
        });
        timeout(limit, received.recv()).await.unwrap().unwrap();
        local
            .execute(
                local.owner,
                "device.revoke",
                json!({"requestId":"two","deviceId":peer}),
            )
            .unwrap();
        release.send(()).unwrap();
        assert_eq!(result.await.unwrap().unwrap_err().code, "forbidden");
        drop(router);
        remote.close().await;
        server.await.unwrap();
    }
}
