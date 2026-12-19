//! Exercise the supervisor with the deterministic provider and real storage.
use super::{App, Outcome, Sink, Thread, json, offline, register};
use crate::worker::{PROVIDER_TIMEOUT, Review};
use lil_code_protocol::{Status, Turn};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::time;

async fn observe(app: &Arc<App>, id: &Value, status: &str) -> Value {
    let mut events = app.bus.subscribe();
    time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = app
                .execute(app.owner, "thread.read", json!({"threadId":id}))
                .unwrap();
            if snapshot["thread"]["status"] == status && snapshot["items"][1]["text"] == "waiting" {
                return snapshot;
            }
            assert_eq!(snapshot["thread"]["status"], "running");
            events.recv().await.unwrap();
        }
    })
    .await
    .expect("worker did not reach the expected state")
}

#[tokio::test]
async fn a_stalled_turn_keeps_its_partial_answer_and_pauses_queued_work() {
    let tmp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(tmp.path()).await;
    let project = register(&app, tmp.path());
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    let turn = call(
        "thread.start",
        json!({
            "requestId":"start","projectId":project,"agent":"fake","prompt":"wait"
        }),
    );
    let id = &turn["threadId"];
    let partial = observe(&app, id, "running").await;
    let queued = call(
        "queue.add",
        json!({
            "requestId":"next","threadId":id,"turnId":turn["turnId"],"prompt":"later"
        }),
    );

    // Advance just the provider timer. Preparation and database work use
    // normal scheduling, so the test does not depend on machine speed.
    time::pause();
    time::advance(PROVIDER_TIMEOUT + Duration::from_millis(1)).await;
    time::resume();
    let failed = observe(&app, id, "failed").await;
    assert_eq!(failed["items"], partial["items"]);
    assert_eq!(failed["turns"][0]["error"], "timeout");
    control.shutdown().await;
    drop((runtime, app));

    let (_runtime, app, control) = offline(tmp.path()).await;
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    let source = || call("thread.read", json!({"threadId":id}));
    let queue = || call("queue.list", json!({"threadId":id}));
    assert_eq!(source()["items"], partial["items"]);
    assert_eq!(queue()["pausedReason"], "failed");
    let request = json!({
        "requestId":"retry","threadId":id,"turnId":turn["turnId"],"expectedHeadTurnId":turn["turnId"]
    });
    let retry = call("turn.retry", request.clone());
    assert_eq!(retry, call("turn.retry", request));
    assert_ne!(retry["threadId"], *id);
    observe(&app, &retry["threadId"], "running").await;
    call(
        "turn.steer",
        json!({
            "requestId":"finish","threadId":retry["threadId"],"turnId":retry["turnId"],"prompt":"done"
        }),
    );
    let completed = observe(&app, &retry["threadId"], "completed").await;
    assert_eq!(completed["items"][3]["text"], "done");
    assert_eq!(source()["turns"], failed["turns"]);
    assert_eq!(queue()["items"][0]["queueId"], queued["queueId"]);
    control.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_review_write_does_not_hide_a_known_provider_failure() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(tmp.path()).await;
    let project = register(&app, tmp.path());
    let thread: Thread = serde_json::from_value(json!({
        "threadId":"thread","turnId":"turn","ownerId":app.lock().unwrap().id(),
        "projectId":project,"agent":"fake","title":"test","location":{"kind":"local"},
        "access":"read","status":"running","updatedAt":0
    }))
    .unwrap();
    let turn = Turn {
        thread_id: thread.thread_id.clone(),
        turn_id: thread.turn_id.clone(),
        owner_id: thread.owner_id.clone(),
        number: 1,
        status: Status::Running,
        error: None,
    };
    app.lock()
        .unwrap()
        .put("thread", &thread.thread_id, &thread)
        .unwrap();
    app.lock()
        .unwrap()
        .put("turn", &thread.turn_id, &turn)
        .unwrap();
    let sink = Sink {
        peer: None,
        app: app.clone(),
        thread: thread.clone(),
        folder: tmp.path().join("project"),
    };
    // Force only this review to exceed the store's 4 MiB record limit.
    // The fallback review rebuilt from the original thread remains writable.
    let mut oversized = thread;
    oversized.owner_id = "x".repeat(4 * 1024 * 1024);
    let review = Review::unavailable(&oversized);
    sink.finish(Outcome::Failed("rate_limited"), review).await;
    let recorded: Turn = app.lock().unwrap().get("turn", "turn").unwrap();
    assert!(recorded.status == Status::Failed);
    assert_eq!(recorded.error.as_deref(), Some("rate_limited"));
    let patch: Value = app.lock().unwrap().get("patch", "turn").unwrap();
    assert_eq!(patch["available"], false);
    assert_eq!(patch["ownerId"], turn.owner_id);
    control.shutdown().await;
}
