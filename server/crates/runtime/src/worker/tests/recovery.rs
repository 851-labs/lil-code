//! Exercise the supervisor with the deterministic provider and real storage.
use super::{App, Outcome, Sink, Thread, json, offline, register};
use crate::worker::{PROVIDER_TIMEOUT, Review, Transcript};
use miso_agents::{Event, Runtime};
use miso_protocol::{Status, Turn};
use miso_store::kinds;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::time;

#[tokio::test]
async fn only_an_unlocked_profile_reclaims_its_own_private_test_copies() {
    use crate::worker::scratch;
    use std::{fs, os::unix::fs::symlink};

    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("profile");
    let owner = offline(tmp.path()).await;
    let abandoned = scratch::create(&profile).unwrap().keep();
    let other = scratch::create(tmp.path()).unwrap().keep();
    fs::write(other.join("keep"), "outside").unwrap();
    symlink(&other, abandoned.join("project")).unwrap();
    let alias = profile.join(format!("command-{}", crate::uid()));
    symlink(&other, &alias).unwrap();
    let unmarked = scratch::create(&profile).unwrap().keep();
    fs::remove_file(unmarked.join(".miso-command")).unwrap();
    let forged = scratch::create(&profile).unwrap().keep();
    fs::remove_file(forged.join(".miso-command")).unwrap();
    symlink(other.join(".miso-command"), forged.join(".miso-command")).unwrap();

    let open = |key| {
        crate::open(
            &profile,
            key,
            Default::default(),
            Some(([127, 0, 0, 1], 8765).into()),
            true,
        )
    };
    assert!(open("isolated preparation test").await.is_err());
    assert!(abandoned.exists());
    drop(owner);
    assert!(open("wrong test passphrase").await.is_err());
    assert!(abandoned.exists());
    let _reopened = offline(tmp.path()).await;
    assert!(!abandoned.exists());
    assert!(alias.is_symlink() && unmarked.exists() && forged.exists());
    assert_eq!(fs::read_to_string(other.join("keep")).unwrap(), "outside");
}

async fn observe(app: &Arc<App>, id: &Value, status: &str) -> Value {
    let mut events = app.journal.subscribe();
    time::timeout(Duration::from_secs(10), async {
        loop {
            let snapshot = app
                .execute(app.owner, "thread.read", json!({"threadId":id}))
                .unwrap();
            if snapshot["thread"]["status"] == status && snapshot["entries"][1]["text"] == "waiting"
            {
                return snapshot;
            }
            assert_eq!(snapshot["thread"]["status"], "running");
            events.changed().await.unwrap();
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
    assert_eq!(failed["entries"], partial["entries"]);
    assert_eq!(failed["turns"][0]["error"], "timeout");
    control.shutdown().await;
    drop((runtime, app));

    let (_runtime, app, control) = offline(tmp.path()).await;
    let call = |name, params| app.execute(app.owner, name, params).unwrap();
    let source = || call("thread.read", json!({"threadId":id}));
    let queue = || call("queue.list", json!({"threadId":id}));
    assert_eq!(source()["entries"], partial["entries"]);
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
    assert_eq!(completed["entries"][3]["text"], "done");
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
        started_at: 1,
        finished_at: None,
        access: thread.access,
        thread_id: thread.thread_id.clone(),
        turn_id: thread.turn_id.clone(),
        owner_id: thread.owner_id.clone(),
        number: 1,
        status: Status::Running,
        error: None,
    };
    app.lock()
        .unwrap()
        .put(kinds::THREAD, &thread.thread_id, &thread)
        .unwrap();
    app.lock()
        .unwrap()
        .put(kinds::TURN, &thread.turn_id, &turn)
        .unwrap();
    let sink = Sink {
        client_id: "owner".into(),
        provider: crate::worker::Provider::Fake,
        app: app.clone(),
        thread: thread.clone(),
        folder: tmp.path().join("project"),
    };
    Transcript::new(sink.clone())
        .emit(Event::Text("before failure".into()))
        .unwrap();
    // Force only this review to exceed the store's 4 MiB record limit.
    // The fallback review rebuilt from the original thread remains writable.
    let mut oversized = thread;
    oversized.owner_id = "x".repeat(4 * 1024 * 1024);
    let review = Review::unavailable(&oversized);
    sink.finish(Outcome::Failed("rate_limited"), review).await;
    let recorded: Turn = app.lock().unwrap().get(kinds::TURN, "turn").unwrap();
    assert!(recorded.status == Status::Failed);
    assert_eq!(recorded.error.as_deref(), Some("rate_limited"));
    let patch = app
        .lock()
        .unwrap()
        .get(crate::db::fixtures::PATCH, "turn")
        .unwrap();
    let page = app.lock().unwrap().page(&sink.thread, None, 1).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].message().unwrap().text, "before failure");
    assert_eq!(patch["available"], false);
    assert_eq!(patch["ownerId"], turn.owner_id);
    control.shutdown().await;
}
