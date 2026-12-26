use super::{Occurrence, StoredTask, enabled};
use crate::{Providers, db::Db, open};
use miso_protocol::Receipt;
use miso_store::testing::Faults;
use serde_json::json;

#[test]
fn saved_definitions_and_event_receipts_survive_restart() {
    let root = tempfile::tempdir().unwrap();
    let open = || Db::open(&root.path().join("profile"), "synthetic task fixture").unwrap();
    let db = open();
    let saved = json!({
        "source": [11, 22],
        "info": {
            "taskId": "t", "projectId": "p", "agent": "fake",
            "accountId": null, "model": null, "access": "read", "prompt": "test",
            "trigger": {"kind": "event", "eventType": "build.done"},
            "paused": true, "nextDueAt": null, "runCount": 1
        }
    });
    let mut task = StoredTask {
        source: (11, 22),
        info: serde_json::from_value(saved["info"].clone()).unwrap(),
    };
    task.info.run_count = 0;
    let turn = Receipt {
        thread_id: "thread".into(),
        turn_id: "turn".into(),
    };
    let tx = db.transaction().unwrap();
    task.record(&db, 1, Occurrence::Event("42".into()), Ok(&turn))
        .unwrap();
    tx.commit().unwrap();
    drop(db);

    let db = open();
    let mut task = StoredTask::get(&db, "t").unwrap();
    task.save(&db).unwrap();
    assert_eq!(json!({"source":task.source,"info":task.info}), saved);
    let receipt = json!({"taskId":"t","runNumber":1,"threadId":"thread","turnId":"turn"});
    let found = db.task_event("t", "42").unwrap().unwrap();
    assert_eq!(serde_json::to_value(&found).unwrap(), receipt);
    let tx = db.transaction().unwrap();
    assert!(
        task.record(&db, 2, Occurrence::Event("42".into()), Ok(&turn))
            .is_err()
    );
    tx.rollback().unwrap();
    assert!(db.task_run("t", 2).is_err());
}

#[tokio::test]
async fn replayed_ticks_rollback_and_coalesce_with_a_finite_attempt_cap() {
    // The real timer can never reach this synthetic fixture during the test.
    const DUE: u64 = 4_102_444_800_000;
    const STEP: u64 = 60_000;
    let root = tempfile::tempdir().unwrap();
    let (runtime, _, control) = open(
        &root.path().join("host"),
        "synthetic timer test",
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let app = control.app();
    let call = |name: &str, params| app.execute(app.owner, name, params).unwrap();
    let project = root.path().join("checkout");
    std::fs::create_dir(&project).unwrap();
    let project = call(
        "project.register",
        json!({"requestId":"p","path":project,"trusted":true}),
    );
    call(
        "task.configure",
        json!({"requestId":"enable","enabled":true}),
    );
    let generation = || enabled(&app.lock().unwrap()).unwrap().unwrap();
    let first = generation();
    let task = call(
        "task.create",
        json!({"requestId":"task","projectId":project["projectId"],"agent":"fake","prompt":"wait",
        "trigger":{"kind":"schedule","dueAt":DUE,"repeat":{"intervalSeconds":60,"maxRuns":2}}}),
    );
    let history = || call("task.runs", task.clone())["runs"].clone();
    call("task.configure", json!({"requestId":"off","enabled":false}));
    call("task.configure", json!({"requestId":"on","enabled":true}));
    let active = generation();
    assert!(!app.tick(&first, DUE).unwrap());
    assert!(app.tick(&active, DUE - 1).unwrap());
    assert_eq!(history(), json!([]));

    // Force a write failure after a launch was prepared. Even its thread,
    // due marker and run count must roll back. No effect may be published.
    app.lock().unwrap().fail_task_run_writes(true).unwrap();
    let late = DUE + 47 * STEP + 500;
    assert!(app.tick(&active, late).is_err());
    assert_eq!(history(), json!([]));
    assert!(app.running.lock().unwrap().is_empty());
    assert_eq!(call("thread.list", json!({}))["threads"], json!([]));
    app.lock().unwrap().fail_task_run_writes(false).unwrap();
    app.tick(&active, late).unwrap();
    app.tick(&active, late).unwrap();
    app.tick(&active, DUE).unwrap();
    let runs = history();
    assert_eq!(runs.as_array().unwrap().len(), 1);
    {
        let db = app.lock().unwrap();
        let id = task["taskId"].as_str().unwrap();
        let due = DUE + 47 * STEP;
        let run = db.task_run(id, 1).unwrap();
        assert_eq!(run.due_at, Some(due));
        assert_eq!(db.task(id).unwrap().0.next_due_at, Some(due + STEP));
        assert_eq!(json!(run), runs[0]);
    }
    assert_eq!(runs[0]["dueAt"], DUE + 47 * STEP);
    assert_eq!(
        call("task.list", json!({}))["tasks"][0]["nextDueAt"],
        DUE + 48 * STEP
    );
    // The fake job is still active. The next slot is a visible failed
    // attempt, consuming the last run without creating a second thread.
    app.tick(&active, DUE + 48 * STEP).unwrap();
    app.tick(&active, DUE + 1000 * STEP).unwrap();
    let runs = history();
    assert_eq!(runs.as_array().unwrap().len(), 2);
    assert_eq!(runs[0]["error"], "busy");
    assert_eq!(runs[0]["status"], "failed");
    assert_eq!(
        call("thread.list", json!({}))["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(call("task.list", json!({}))["tasks"][0]["nextDueAt"].is_null());
    control.shutdown().await;
    drop(runtime);
}
