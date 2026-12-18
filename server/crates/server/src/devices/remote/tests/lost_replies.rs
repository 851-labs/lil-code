//! Drop a successful response between the execution owner's commit and the
//! QUIC write. Both endpoints use real device identities and encrypted stores.

use crate::{
    App, Providers,
    db::Db,
    devices::{self, wire::Reply},
    error::Result,
    transport::Transport,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};

async fn device(path: &Path) -> Arc<App> {
    let db = Db::open(path, "isolated retry test profile").unwrap();
    let net = Transport::bind(db.transport_key(), ([127, 0, 0, 1], 0).into())
        .await
        .unwrap();
    devices::init(&db, net.address()).unwrap();
    let owner = *blake3::hash(crate::token().as_bytes()).as_bytes();
    App::new(db, Providers::default(), Some(net), owner)
}

async fn call(app: &Arc<App>, name: &'static str, input: Value) -> Result<Value> {
    let app = app.clone();
    tokio::task::spawn_blocking(move || app.execute(app.owner, name, input))
        .await
        .unwrap()
}

async fn snapshot(host: &Arc<App>, receipt: &Value, status: &str) -> Value {
    let mut changes = host.bus.subscribe();
    let query = json!({"threadId":receipt["threadId"]});
    timeout(Duration::from_secs(10), async {
        loop {
            let state = host
                .execute(host.owner, "thread.read", query.clone())
                .unwrap();
            assert_eq!(state["thread"]["turnId"], receipt["turnId"]);
            if state["thread"]["status"] == status {
                return state;
            }
            changes.recv().await.unwrap();
        }
    })
    .await
    .expect("no committed progress")
}

async fn paired_start_request(host: &Arc<App>, controller: &Arc<App>, root: &Path) -> Value {
    let invite = call(host, "device.invite", json!({"requestId":"invite"}))
        .await
        .unwrap();
    call(
        controller,
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await
    .unwrap();
    let folder = root.join("project");
    std::fs::create_dir(&folder).unwrap();
    let project = call(
        host,
        "project.register",
        json!({"requestId":"register","path":folder,"trusted":true}),
    )
    .await
    .unwrap();
    json!({
        "requestId": "start",
        "ownerId": host.lock().unwrap().id(),
        "projectId": project["projectId"],
        "agent": "fake",
        "prompt": "ask"
    })
}

fn check_retry_guidance(message: &str) {
    for part in ["same controller", "same requestId", "input"] {
        assert!(message.contains(part), "missing {part} in {message}");
    }
}

struct ReplyLoss {
    armed: Arc<AtomicBool>,
    dropped: mpsc::Receiver<Value>,
}

impl ReplyLoss {
    async fn after_commit(
        &mut self,
        client: &Arc<App>,
        name: &'static str,
        input: &Value,
    ) -> Value {
        self.armed.store(true, Ordering::SeqCst);
        let error = call(client, name, input.clone()).await.unwrap_err();
        assert_eq!(error.code, "owner_unavailable");
        check_retry_guidance(error.message);
        // An incidental dial failure is not evidence of a lost success.
        self.dropped
            .try_recv()
            .expect("owner must have returned success")
    }
}

#[tokio::test]
async fn replay_after_lost_peer_replies_never_runs_or_applies_a_decision_twice() {
    let root = tempfile::tempdir().unwrap();
    let host = device(&root.path().join("host")).await;
    let controller = device(&root.path().join("controller")).await;
    let host_id = host.lock().unwrap().id();
    let controller_id = controller.lock().unwrap().id();
    let (tx, dropped) = mpsc::channel(1);
    let armed = Arc::new(AtomicBool::new(false));
    let mut loss = ReplyLoss {
        armed: armed.clone(),
        dropped,
    };
    let owner = host.clone();
    let net = host.net.as_ref().unwrap().clone();
    let server = tokio::spawn(net.clone().serve(move |peer, packet| {
        let bytes = owner.incoming(peer.to_string(), &packet).ok()?;
        if let Reply::Remote(Ok(receipt)) = serde_json::from_slice(&bytes).ok()?
            && armed.swap(false, Ordering::SeqCst)
        {
            tx.try_send(receipt).unwrap();
            // The real transport resets this stream without a response frame.
            return None;
        }
        Some(bytes)
    }));

    let start = paired_start_request(&host, &controller, root.path()).await;
    let first = loss
        .after_commit(&controller, "remote.thread.start", &start)
        .await;
    let waiting = snapshot(&host, &first, "waiting").await;
    let mut changed = start.clone();
    changed["prompt"] = json!("different");
    assert_eq!(
        call(&controller, "remote.thread.start", changed)
            .await
            .unwrap_err()
            .code,
        "request_conflict"
    );
    assert_eq!(
        call(&controller, "remote.thread.start", start.clone())
            .await
            .unwrap(),
        first
    );

    let id = &first["threadId"];
    let approval = json!({
        "requestId":"approve", "ownerId":host_id, "threadId":id, "turnId":first["turnId"],
        "approvalId":waiting["pending"][0]["approvalId"], "decision":"allowOnce"
    });
    let accepted = loss
        .after_commit(&controller, "remote.approval.respond", &approval)
        .await;
    assert_eq!(accepted, json!({"ok":true}));
    snapshot(&host, &first, "completed").await;

    let follow = json!({"requestId":"follow","ownerId":host_id,"threadId":id,"prompt":"ask"});
    let second = loss
        .after_commit(&controller, "remote.turn.start", &follow)
        .await;
    let next = snapshot(&host, &second, "waiting").await;
    // Retrying the first decision returns its receipt even with a second
    // action now outstanding. It must never answer that newer action.
    assert_eq!(
        call(&controller, "remote.approval.respond", approval)
            .await
            .unwrap(),
        accepted
    );
    assert_eq!(
        snapshot(&host, &second, "waiting").await["pending"],
        next["pending"]
    );

    let stop =
        json!({"requestId":"cancel","ownerId":host_id,"threadId":id,"turnId":second["turnId"]});
    let cancelled = loss
        .after_commit(&controller, "remote.turn.cancel", &stop)
        .await;
    let done = snapshot(&host, &second, "cancelled").await;
    let stale = json!({
        "requestId":"late", "ownerId":host_id, "threadId":id, "turnId":second["turnId"],
        "approvalId":next["pending"][0]["approvalId"], "decision":"allowOnce"
    });
    assert_eq!(
        call(&controller, "remote.approval.respond", stale)
            .await
            .unwrap_err()
            .code,
        "stale_approval"
    );
    assert_eq!(
        call(&controller, "remote.turn.cancel", stop).await.unwrap(),
        cancelled
    );
    assert_eq!(
        call(&controller, "remote.turn.start", follow)
            .await
            .unwrap(),
        second
    );
    let replayed = snapshot(&host, &second, "cancelled").await;
    assert_eq!(replayed, done);
    assert_eq!(replayed["turns"].as_array().unwrap().len(), 2);
    let tools = replayed["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "tool")
        .collect::<Vec<_>>();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["turnId"], first["turnId"]);
    assert_eq!(tools[0]["text"], "approved");

    call(
        &host,
        "device.revoke",
        json!({"requestId":"revoke","deviceId":controller_id}),
    )
    .await
    .unwrap();
    assert_eq!(
        call(&controller, "remote.thread.start", start)
            .await
            .unwrap_err()
            .code,
        "forbidden"
    );
    controller.net.as_ref().unwrap().close().await;
    net.close().await;
    server.await.unwrap();
}

#[tokio::test]
async fn group_change_after_dispatch_requires_refresh_before_replaying_the_receipt() {
    let root = tempfile::tempdir().unwrap();
    let host = device(&root.path().join("host")).await;
    let controller = device(&root.path().join("controller")).await;
    let other = device(&root.path().join("other")).await;
    let owner_id = host.lock().unwrap().id();
    let net = host.net.as_ref().unwrap().clone();

    // Hold the first committed response until the controller has learned
    // of a third device joining. The owner and caller remain full members.
    let (committed, receipt) = oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let hold = Mutex::new(Some((committed, wait)));
    let owner = host.clone();
    let limit = Duration::from_secs(10);
    let server = tokio::spawn(net.clone().serve(move |peer, packet| {
        let bytes = owner.incoming(peer.to_string(), &packet).ok()?;
        if let Reply::Remote(Ok(receipt)) = serde_json::from_slice(&bytes).ok()?
            && let Some((committed, wait)) = hold.lock().unwrap().take()
        {
            committed.send(receipt).unwrap();
            wait.recv_timeout(limit).unwrap();
        }
        Some(bytes)
    }));
    let mut start = paired_start_request(&host, &controller, root.path()).await;
    start["prompt"] = json!("complete");
    let caller = controller.clone();
    let command = start.clone();
    let pending = tokio::spawn(async move { call(&caller, "remote.thread.start", command).await });
    let receipt = timeout(limit, receipt).await.unwrap().unwrap();

    let invite = call(&host, "device.invite", json!({"requestId":"another"}))
        .await
        .unwrap();
    call(
        &other,
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await
    .unwrap();
    controller
        .sync_peer(&owner_id, net.address())
        .await
        .unwrap();
    release.send(()).unwrap();
    let error = pending.await.unwrap().unwrap_err();
    assert_eq!(error.code, "stale_group");
    assert!(error.message.contains("sync"));
    check_retry_guidance(error.message);

    // Also exercise the owner's roster check before an existing receipt
    // can be replayed. The controller is one membership generation behind.
    let other_id = other.lock().unwrap().id();
    call(
        &host,
        "device.revoke",
        json!({"requestId":"remove","deviceId":other_id}),
    )
    .await
    .unwrap();
    let rejected = call(&controller, "remote.thread.start", start.clone())
        .await
        .unwrap_err();
    assert_eq!(rejected.code, "stale_group");
    check_retry_guidance(rejected.message);
    controller
        .sync_peer(&owner_id, net.address())
        .await
        .unwrap();
    assert_eq!(
        call(&controller, "remote.thread.start", start)
            .await
            .unwrap(),
        receipt
    );
    let state = snapshot(&host, &receipt, "completed").await;
    assert_eq!(state["turns"].as_array().unwrap().len(), 1);
    let list = call(&host, "thread.list", json!({})).await.unwrap();
    assert_eq!(list["threads"].as_array().unwrap().len(), 1);

    other.net.as_ref().unwrap().close().await;
    controller.net.as_ref().unwrap().close().await;
    net.close().await;
    server.await.unwrap();
}
