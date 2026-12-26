//! Receipt insertion is the final fallible write before a local turn commits.

use crate::{App, Change, Control, Providers, Runtime, open};
use miso_store::kinds;
use miso_store::testing::Faults;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

async fn offline(root: &Path) -> (Runtime, Arc<App>, Control) {
    let (runtime, _, control) = open(
        &root.join("profile"),
        "isolated receipt tests",
        Providers::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap();
    (runtime, control.app(), control)
}

fn register(app: &Arc<App>, root: &Path) -> String {
    let path = root.join("checkout");
    std::fs::create_dir(&path).unwrap();
    let project = app
        .execute(
            app.owner,
            "project.register",
            json!({"requestId":"project","path":path,"trusted":true}),
        )
        .unwrap();
    project["projectId"].as_str().unwrap().to_owned()
}

// No await on the single-thread runtime until all checks finish. Launch
// registers the worker synchronously, but the worker cannot emit events yet.
fn retry_launch(
    app: &Arc<App>,
    project: &str,
    method: &str,
    input: Value,
    check_rollback: impl FnOnce(),
) -> Value {
    let mut events = app.bus.subscribe();
    let request = input["requestId"].as_str().unwrap();
    let submit = || app.execute(app.owner, method, input.clone());
    let revision = || app.lock().unwrap().revision().unwrap();
    let before = revision();
    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(submit().unwrap_err().code, "internal");
    assert_eq!(revision(), before);
    assert!(!app.lock().unwrap().has_receipt("owner", request).unwrap());
    assert!(app.running.lock().unwrap().is_empty());
    assert!(events.is_empty());
    check_rollback();

    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    let receipt = submit().unwrap();
    let turn = receipt["turnId"].as_str().unwrap();
    assert!(app.lock().unwrap().has_receipt("owner", request).unwrap());
    assert!(
        matches!(events.try_recv(), Ok(Change::Thread {project: Some(id), ..}) if id == project)
    );
    let worker = app.running.lock().unwrap()[turn].clone();
    let committed = revision();
    assert!(committed > before);
    assert_eq!(submit().unwrap(), receipt);
    assert_eq!(revision(), committed);
    assert!(events.is_empty());
    assert_eq!(app.running.lock().unwrap().len(), 1);

    // A second launch with the same turn ID would replace the first token.
    assert!(!worker.is_cancelled());
    app.stop(turn);
    assert!(worker.is_cancelled());
    receipt
}

#[tokio::test(flavor = "current_thread")]
async fn failed_start_receipt_rolls_back_and_retry_launches_once() {
    let root = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(root.path()).await;
    let project = register(&app, root.path());
    let receipt = retry_launch(
        &app,
        &project,
        "thread.start",
        json!({"requestId":"start","projectId":project,"agent":"fake","prompt":"wait"}),
        || {
            let db = app.lock().unwrap();
            assert!(db.list(kinds::THREAD).unwrap().is_empty());
            assert!(db.list(kinds::TURN).unwrap().is_empty());
            assert!(db.list(kinds::ENTRY).unwrap().is_empty());
        },
    );
    let threads = app.execute(app.owner, "thread.list", json!({})).unwrap();
    let rows = threads["threads"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["threadId"], receipt["threadId"]);
    assert_eq!(rows[0]["turnId"], receipt["turnId"]);
    control.shutdown().await;
}

#[tokio::test(flavor = "current_thread")]
async fn failed_resume_receipt_preserves_the_paused_head_and_retry_launches_once() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, app, control) = offline(root.path()).await;
    let project = register(&app, root.path());
    let first = app
        .execute(
            app.owner,
            "thread.start",
            json!({"requestId":"start","projectId":project,"agent":"fake","prompt":"wait"}),
        )
        .unwrap();
    let id = &first["threadId"];
    let queued = app
        .execute(
            app.owner,
            "queue.add",
            json!({"requestId":"add","threadId":id,"turnId":first["turnId"],"prompt":"wait"}),
        )
        .unwrap();
    // Interrupt before the worker polls. Reopen the actual paused queue.
    control.shutdown().await;
    drop((runtime, app));

    let (_runtime, app, control) = offline(root.path()).await;
    let read = |method| {
        app.execute(app.owner, method, json!({"threadId":id}))
            .unwrap()
    };
    let paused = read("queue.list");
    assert_eq!(paused["pausedReason"], "interrupted");
    assert_eq!(paused["items"][0]["queueId"], queued["queueId"]);
    let previous = read("thread.read");
    let receipt = retry_launch(
        &app,
        &project,
        "queue.resume",
        json!({
            "requestId":"resume","threadId":id,
            "turnId":first["turnId"],"queueId":queued["queueId"]
        }),
        || {
            assert_eq!(read("queue.list"), paused);
            assert_eq!(read("thread.read"), previous);
        },
    );
    assert_eq!(receipt["threadId"], first["threadId"]);
    assert_eq!(receipt["turnId"], queued["queueId"]);
    assert_eq!(read("queue.list")["items"], json!([]));
    let snapshot = read("thread.read");
    assert_eq!(snapshot["turns"].as_array().unwrap().len(), 2);
    assert_eq!(snapshot["turns"][1]["turnId"], queued["queueId"]);
    control.shutdown().await;
}

#[tokio::test]
async fn section_order_and_name_publish_together_only_after_commit() {
    let root = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(root.path()).await;
    let mut events = app.bus.subscribe();
    let create = || {
        app.execute(
            app.owner,
            "section.create",
            json!({
                "requestId":"create","name":"Work"
            }),
        )
    };
    let read = || app.execute(app.owner, "sidebar.read", json!({})).unwrap();
    let before = app.lock().unwrap().revision().unwrap();
    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(create().unwrap_err().code, "internal");
    assert_eq!(read()["sections"], json!([]));
    assert_eq!(app.lock().unwrap().revision().unwrap(), before);
    assert!(events.is_empty());
    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    let created = create().unwrap();
    assert!(matches!(events.try_recv(), Ok(Change::Sidebar)));
    assert_eq!(create().unwrap(), created);
    assert!(events.is_empty());
    assert_eq!(
        read()["sections"],
        json!([{
            "sectionId":created["sectionId"], "name":"Work", "threadIds":[]
        }])
    );
    control.shutdown().await;
}

#[tokio::test]
async fn a_failed_receipt_neither_publishes_nor_consumes_the_request_id() {
    use tokio::sync::broadcast::error::TryRecvError;

    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("checkout");
    std::fs::create_dir(&project).unwrap();
    let (_runtime, app, control) = offline(root.path()).await;
    let mut events = app.bus.subscribe();
    let register = || {
        app.execute(
            app.owner,
            "project.register",
            json!({
                "requestId": "same",
                "path": project
            }),
        )
    };

    // Simulate failure after creating the project and before COMMIT.
    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(register().unwrap_err().code, "internal");
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    {
        let db = app.lock().unwrap();
        assert!(db.list(kinds::PROJECT).unwrap().is_empty());
        assert!(!db.has_receipt("owner", "same").unwrap());
        db.fail_receipt_writes(false).unwrap();
    }
    let result = register().unwrap();
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if result["projectId"] == id));
    assert_eq!(register().unwrap(), result);
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    control.shutdown().await;
}

#[tokio::test]
async fn an_interrupted_git_process_keeps_its_reservation_and_requests_a_refresh() {
    use crate::{api::retries, commit::HostWrite, projects::vcs};

    let root = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = offline(root.path()).await;
    let project = register(&app, root.path());
    let mut events = app.bus.subscribe();
    let input =
        json!({"requestId":"switch","projectId":project,"name":"topic","expectedState":"reviewed"});
    let method = "git.branch.switch";
    let key = retries::identify("owner", method, &input).unwrap();
    {
        let db = app.lock().unwrap();
        let write = HostWrite::new(&app, &db, &key, vcs::uncertain);
        let error = write
            .apply::<()>(Some(Change::Project(project.clone())), || {
                Err(miso_projects::Error::GitUncertain.into())
            })
            .unwrap_err();
        assert_eq!(error.code, "git_uncertain");
    }
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == project));
    assert_eq!(
        app.execute(app.owner, method, input).unwrap_err().code,
        "git_uncertain"
    );
    assert!(events.is_empty());
    control.shutdown().await;
}
