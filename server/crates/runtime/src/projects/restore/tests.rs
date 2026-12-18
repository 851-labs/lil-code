//! Drive Undo through the real dispatcher and a disposable Git repository.
//! The only injected failures are SQLite triggers on this profile.
use crate::{App, Change, Providers, open};
use lil_code_store::testing::Faults;
use serde_json::{Value, json};
use std::{fs, sync::Arc, time::Duration};

async fn wait_for(app: &Arc<App>, thread: &Value, wanted: &str) {
    let mut changes = app.bus.subscribe();
    let query = json!({"threadId":thread});
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let view = app
                .execute(app.owner, "thread.read", query.clone())
                .unwrap();
            if view["thread"]["status"] == wanted {
                return;
            }
            changes.recv().await.unwrap();
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn receipt_failures_before_and_after_an_undo_never_repeat_the_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("project");
    fs::create_dir(&root).unwrap();
    assert!(
        std::process::Command::new("/usr/bin/git")
            .current_dir(&root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(["init", "-q", "--template=", "--initial-branch=main"])
            .status()
            .unwrap()
            .success()
    );
    let profile = tmp.path().join("profile");
    let passphrase = "isolated receipt test";
    let (runtime, _, control) = open(&profile, passphrase, Providers::default(), None, false)
        .await
        .unwrap();
    let app = control.app();
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let project = call(
        "project.register",
        json!({"requestId":"add","path":root,"trusted":true}),
    )["projectId"]
        .clone();
    let turn = call(
        "thread.start",
        json!({
            "requestId":"edit","projectId":project,"agent":"fake","access":"edit","prompt":"ask"
        }),
    );
    let thread = &turn["threadId"];
    wait_for(&app, thread, "waiting").await;
    let first = root.join("first.txt");
    let second = root.join("second.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    call(
        "turn.cancel",
        json!({"requestId":"cancel","threadId":thread,"turnId":turn["turnId"]}),
    );
    wait_for(&app, thread, "cancelled").await;
    let preview = |name: &str| {
        let mut input =
            json!({"projectId":project,"threadId":thread,"turnId":turn["turnId"],"path":name});
        let plan = call("changes.preview", input.clone());
        assert_eq!(plan["action"], "remove");
        input["expectedState"] = plan["expectedState"].clone();
        input["requestId"] = json!(name);
        input
    };
    let before = preview("first.txt");
    let after = preview("second.txt");
    let restore = |p: &Value| app.execute(app.owner, "changes.restore", p.clone());
    let mut events = app.bus.subscribe();

    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(restore(&before).unwrap_err().code, "internal");
    assert_eq!(fs::read_to_string(&first).unwrap(), "first");
    assert!(events.try_recv().is_err());
    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    assert_eq!(restore(&before).unwrap()["ok"], true);
    assert!(!first.exists());
    assert!(matches!(events.try_recv(),Ok(Change::Project(id)) if id==project));

    app.lock().unwrap().fail_receipt_completion().unwrap();
    assert_eq!(restore(&after).unwrap_err().code, "restore_uncertain");
    assert!(!second.exists());
    assert!(matches!(events.try_recv(),Ok(Change::Project(id)) if id==project));
    control.shutdown().await;
    drop((runtime, app));

    fs::write(&first, "new first").unwrap();
    fs::write(&second, "new second").unwrap();
    let (_runtime, _, control) = open(&profile, passphrase, Providers::default(), None, false)
        .await
        .unwrap();
    let app = control.app();
    assert_eq!(
        app.execute(app.owner, "changes.restore", before).unwrap()["ok"],
        true
    );
    assert_eq!(
        app.execute(app.owner, "changes.restore", after)
            .unwrap_err()
            .code,
        "restore_uncertain"
    );
    assert_eq!(fs::read_to_string(first).unwrap(), "new first");
    assert_eq!(fs::read_to_string(second).unwrap(), "new second");
    control.shutdown().await;
}
