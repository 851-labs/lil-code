//! Public in-process calls with an encrypted profile and no HTTP listener.
#![forbid(unsafe_code)]

use lil_code_runtime::{Control, Kind, Runtime, Subscription, open};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(10);

async fn offline(root: &Path) -> (Runtime, String, Control) {
    open(
        &root.join("profile"),
        "isolated runtime test",
        Default::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap()
}

async fn until(
    runtime: &Runtime,
    token: &str,
    changes: &mut Subscription,
    receipt: &Value,
    state: &str,
) -> Value {
    let read = json!({"threadId":receipt["threadId"]});
    timeout(LIMIT, async {
        loop {
            let snapshot = runtime
                .call(token, "thread.read", read.clone())
                .await
                .unwrap();
            assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
            if snapshot["thread"]["status"] == state {
                return snapshot;
            }
            changes.recv().await.expect("subscription closed early");
        }
    })
    .await
    .expect("missing turn transition")
}

#[tokio::test]
async fn a_turn_and_its_approval_survive_retries_and_a_profile_reopen() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let registered = runtime
        .call(
            &owner,
            "project.register",
            json!({"requestId":"register","path":project,"trusted":true}),
        )
        .await
        .unwrap();
    let mut events = runtime.subscribe(&owner).await.unwrap();
    let request = json!({
        "requestId":"start","projectId":registered["projectId"],
        "agent":"fake","prompt":"ask","access":"edit"
    });
    let receipt = runtime
        .call(&owner, "thread.start", request.clone())
        .await
        .unwrap();
    let hint = timeout(LIMIT, events.recv()).await.unwrap().unwrap();
    assert_eq!(hint.project_id.as_deref(), registered["projectId"].as_str());
    let pending = until(&runtime, &owner, &mut events, &receipt, "waiting").await;
    let decision = json!({
        "requestId":"respond","threadId":receipt["threadId"],"turnId":receipt["turnId"],
        "approvalId":pending["pending"][0]["approvalId"],"decision":"deny"
    });
    // A different encoding of the enum must neither approve the action nor
    // consume the request ID needed for a valid decision.
    let mut malformed = decision.clone();
    malformed["decision"] = json!({"allowOnce": null});
    let error = runtime
        .call(&owner, "approval.respond", malformed)
        .await
        .unwrap_err();
    assert_eq!(error.kind, Kind::Invalid);
    let still_waiting = until(&runtime, &owner, &mut events, &receipt, "waiting").await;
    assert_eq!(still_waiting["pending"], pending["pending"]);
    let respond = || runtime.call(&owner, "approval.respond", decision.clone());
    let result = respond().await.unwrap();
    assert_eq!(respond().await.unwrap(), result);
    let done = until(&runtime, &owner, &mut events, &receipt, "completed").await;
    assert_eq!(done["pending"], json!([]));
    assert_eq!(done["items"][1]["text"], "denied");
    control.shutdown().await;
    drop(runtime);

    // Holding a subscription must not keep a profile locked or let an old token back in.
    let (reopened, fresh, control) = offline(root.path()).await;
    assert!(timeout(LIMIT, events.recv()).await.unwrap().is_none());
    assert_eq!(
        reopened
            .call(&owner, "server.hello", json!({}))
            .await
            .unwrap_err()
            .kind,
        Kind::Unauthorized
    );
    assert_eq!(
        reopened
            .call(&fresh, "thread.start", request)
            .await
            .unwrap(),
        receipt
    );
    let history = reopened
        .call(
            &fresh,
            "thread.read",
            json!({"threadId":receipt["threadId"]}),
        )
        .await
        .unwrap();
    assert_eq!(history["items"], done["items"]);
    assert_eq!(history["turns"], done["turns"]);
    control.shutdown().await;
}

#[tokio::test]
async fn revocation_hides_changes_that_were_queued_while_the_reader_was_idle() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let issue = runtime
        .call(
            &owner,
            "client.issue",
            json!({"requestId":"issue","scopes":["read"]}),
        )
        .await
        .unwrap();
    let reader = issue["token"].as_str().unwrap();
    let mut changes = runtime.subscribe(reader).await.unwrap();
    runtime
        .call(
            &owner,
            "preferences.set",
            json!({"requestId":"write","key":"theme","value":"dark"}),
        )
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "client.revoke",
            json!({"requestId":"revoke","clientId":issue["clientId"]}),
        )
        .await
        .unwrap();
    assert!(timeout(LIMIT, changes.recv()).await.unwrap().is_none());
    assert!(matches!(runtime.subscribe(reader).await, Err(e) if e.kind==Kind::Unauthorized));
    control.shutdown().await;
}
