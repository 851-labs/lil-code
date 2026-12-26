use super::*;
use crate::{Providers, open, transport::Transport};
use iroh_base::SecretKey;
use miso_store::kinds;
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
fn remote_login_guidance_is_scoped_to_starting_provider_work() {
    for start in [
        Expected::Start(None),
        Expected::Start(Some("thread".into())),
    ] {
        for (code, kind, hint) in [
            ("reauth_required", Kind::Conflict, "remote.login.start"),
            ("agent_unavailable", Kind::Conflict, "agent.inspect"),
            ("network_disabled", Kind::Conflict, "networking is disabled"),
            ("forbidden", Kind::Forbidden, "pairing"),
        ] {
            let err = start.rejection(code.to_owned());
            assert_eq!((err.kind, err.code), (kind, code));
            assert!(err.message.contains(hint));
        }
        let unknown = start.rejection("private provider message".into());
        assert_eq!(unknown.code, "owner_unavailable");
        assert!(!unknown.message.contains("private"));
    }
    for other in [Expected::Ack, Expected::List("thread".into())] {
        let denied = other.rejection("forbidden".into());
        assert_eq!(denied.message, Error::forbidden().message);
    }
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
fn a_start_without_both_ids_is_an_uncertain_result() {
    for receipt in [
        json!({"threadId":"","turnId":"turn"}),
        json!({"threadId":"thread","turnId":"  "}),
        json!({"threadId":"thread","turnId":"turn\n"}),
    ] {
        assert_eq!(
            Expected::Start(None)
                .verify("owner", receipt)
                .unwrap_err()
                .code,
            "owner_unavailable"
        );
    }
}

#[test]
fn a_remote_approval_requires_a_complete_one_time_choice() {
    let reply = json!({"ownerId":"owner","pending":[{
        "threadId":"thread","turnId":"turn","approvalId":"action","agent":"fake","cwd":"/project",
        "action":{"kind":"demo"},"scope":"once","choices":["allowOnce","deny"],
        "expiresAt":crate::now() + 60_000
    }]});
    for (key, value) in [
        ("choices", json!(["allowAlways", "deny"])),
        ("choices", json!(["allowOnce", "allowOnce"])),
        ("approvalId", json!("")),
        ("turnId", json!(" ")),
        ("agent", json!("")),
        ("cwd", json!("")),
        ("action", Value::Null),
        ("action", json!({})),
        ("action", json!({"kind":" "})),
        ("action", json!({"kind":"command","scope":"always"})),
    ] {
        let mut malformed = reply.clone();
        malformed["pending"][0][key] = value;
        assert_eq!(
            Expected::List("thread".into())
                .verify("owner", malformed)
                .unwrap_err()
                .code,
            "owner_unavailable",
            "{key}"
        );
    }
}

#[test]
fn known_remote_actions_need_a_complete_preview() {
    let verify = |agent: &str, action: Value| {
        let reply = json!({"ownerId":"owner","pending":[{
            "threadId":"thread", "turnId":"turn", "approvalId":"action", "agent":agent,
            "cwd":"/project", "action":action, "scope":"once", "choices":["allowOnce","deny"],
            "expiresAt":crate::now() + 60_000
        }]});
        Expected::List("thread".into()).verify("owner", reply)
    };
    let command = json!({
        "kind":"command", "command":"make test", "cwd":"/project/subdir", "scope":"once"
    });
    let patch = json!({
        "kind":"fileChange", "cwd":"/project", "scope":"once",
        "changes":[{"path":"README.md","kind":{"type":"update"},"diff":"+sample\n"}]
    });
    let edit = json!({
        "kind":"fileChange", "cwd":"/project", "scope":"once", "toolCallId":"file-1",
        "changes":[{"type":"diff","path":"/project/new.md","oldText":null,"newText":"hello"}]
    });
    for (agent, action) in [
        (
            "fake",
            json!({"kind":"demo","description":"Record a simulated tool result"}),
        ),
        ("codex", command.clone()),
        ("opencode", command.clone()),
        ("codex", patch.clone()),
        ("opencode", edit.clone()),
    ] {
        let expected = action.clone();
        assert_eq!(
            verify(agent, action).unwrap()["pending"][0]["action"],
            expected
        );
    }
    for (agent, action, field) in [
        ("codex", &command, "command"),
        ("opencode", &command, "cwd"),
        ("codex", &patch, "cwd"),
        ("opencode", &edit, "changes"),
    ] {
        for value in [None, Some(Value::Null), Some(json!("  ")), Some(json!([]))] {
            let mut malformed = action.clone();
            if let Some(value) = value {
                malformed[field] = value;
            } else {
                malformed.as_object_mut().unwrap().remove(field);
            }
            assert_eq!(
                verify(agent, malformed).unwrap_err().code,
                "owner_unavailable",
                "{field}"
            );
        }
    }
    for changes in [
        json!([{}]),
        json!([{"path":"README.md","kind":{"type":"update"}}]),
        json!([{"type":"diff","path":"/project/new.md","oldText":null}]),
        json!([patch["changes"][0], null]),
    ] {
        let mut malformed = patch.clone();
        malformed["changes"] = changes;
        assert_eq!(
            verify("codex", malformed).unwrap_err().code,
            "owner_unavailable"
        );
    }
}

#[test]
fn mismatched_or_expired_action_is_never_shown_as_live() {
    let mut reply = json!({"ownerId":"a","pending":[{
        "threadId":"t","turnId":"u","approvalId":"action","agent":"fake","cwd":"/project",
        "action":{"kind":"demo"},"scope":"once","choices":["allowOnce","deny"],"expiresAt":crate::now() + 60_000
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
    let (_runtime, _, control) = open(
        &temp.path().join("local"),
        "isolated expiry test",
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let app = control.app();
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
        db.write_local(
            kinds::APPROVAL.json_fixture(),
            turn["turnId"].as_str().unwrap(),
            &action,
        )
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
    let (runtime, _, control) = open(
        &temp.path().join("local"),
        "isolated profile fixture",
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let local = control.app();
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
    drop(runtime);
    remote.close().await;
    server.await.unwrap();
}

mod lost_replies;
mod negotiation;
pub(super) mod paired;
