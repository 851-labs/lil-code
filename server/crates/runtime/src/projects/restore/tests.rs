//! Exercise undo and worktree cleanup through the real dispatcher and Git.
//! The only injected failures are SQLite triggers on this profile.
mod grants;

use crate::{App, Change, Providers, open};
use lil_code_store::testing::Faults;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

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

fn git(root: &Path, args: &[&str]) {
    assert!(
        std::process::Command::new("/usr/bin/git")
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid"
            ])
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}

fn repository(tmp: &Path) -> PathBuf {
    let root = tmp.join("project");
    fs::create_dir(&root).unwrap();
    git(
        &root,
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    root
}

#[tokio::test]
async fn receipt_failures_before_and_after_an_undo_never_repeat_the_write() {
    let tmp = tempfile::tempdir().unwrap();
    let root = repository(tmp.path());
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

async fn profile(tmp: &Path) -> (crate::Runtime, Arc<App>, crate::Control) {
    let (runtime, _, control) = open(
        &tmp.join("profile"),
        "isolated worktree test",
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    (runtime, control.app(), control)
}

#[tokio::test]
async fn undo_requires_edit_access_both_now_and_on_the_reviewed_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let root = repository(tmp.path());
    let (_runtime, app, control) = profile(tmp.path()).await;
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let project = call(
        "project.register",
        json!({"requestId":"add","path":root,"trusted":true}),
    )["projectId"]
        .clone();
    let edit = call(
        "thread.start",
        json!({
            "requestId":"edit","projectId":project,"agent":"fake","access":"edit","prompt":"ask"
        }),
    );
    let thread = &edit["threadId"];
    wait_for(&app, thread, "waiting").await;
    let file = root.join("created.txt");
    fs::write(&file, "reviewed").unwrap();
    call(
        "turn.cancel",
        json!({"requestId":"cancel","threadId":thread,"turnId":edit["turnId"]}),
    );
    wait_for(&app, thread, "cancelled").await;

    let preview = |turn: &Value| {
        json!({
            "projectId":project,"threadId":thread,"turnId":turn["turnId"],"path":"created.txt"
        })
    };
    let follow = |prior: &Value, access: &str| {
        call(
            "turn.start",
            json!({
                "requestId":format!("next-{access}"),"threadId":thread,
                "expectedHeadTurnId":prior["turnId"],"access":access,"prompt":"hello"
            }),
        )
    };
    let mut restore = preview(&edit);
    restore["expectedState"] = call("changes.preview", restore.clone())["expectedState"].clone();
    restore["requestId"] = json!("undo");
    let read = follow(&edit, "read");
    wait_for(&app, thread, "completed").await;
    assert_eq!(
        app.execute(app.owner, "changes.restore", restore)
            .unwrap_err()
            .code,
        "forbidden"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), "reviewed");
    follow(&read, "edit");
    wait_for(&app, thread, "completed").await;
    assert_eq!(
        app.execute(app.owner, "changes.preview", preview(&read))
            .unwrap_err()
            .code,
        "forbidden"
    );
    assert_eq!(call("changes.preview", preview(&edit))["action"], "remove");
    control.shutdown().await;
}

async fn managed_worktree(app: &Arc<App>, tmp: &Path) -> (Value, PathBuf) {
    let source = repository(tmp);
    fs::write(source.join("tracked.txt"), "baseline\n").unwrap();
    git(&source, &["add", "--", "tracked.txt"]);
    git(&source, &["commit", "-qm", "fixture"]);

    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let project = call(
        "project.register",
        json!({"requestId":"register","path":source,"trusted":true}),
    )["projectId"]
        .clone();
    let turn = call(
        "thread.start",
        json!({
            "requestId":"start","projectId":project,"agent":"fake","prompt":"hello","access":"read",
            "location":{"kind":"newWorktree","base":"HEAD"}
        }),
    );
    let thread = &turn["threadId"];
    wait_for(app, thread, "completed").await;
    let view = call("thread.read", json!({"threadId":thread}));
    let path = PathBuf::from(view["thread"]["path"].as_str().unwrap());
    assert_eq!(
        fs::read_to_string(path.join("tracked.txt")).unwrap(),
        "baseline\n"
    );
    let list = call(
        "worktree.list",
        json!({"projectId":project,"threadId":thread}),
    );
    let tree = &list["worktrees"][0];
    assert_eq!(tree["threadId"], *thread);
    assert_eq!(tree["state"], "clean");
    let request = json!({
        "requestId":"remove","projectId":project,"threadId":thread,
        "expectedState":tree["expectedState"].as_str().unwrap()
    });
    (request, path)
}

#[tokio::test]
async fn a_downgraded_worktree_keeps_its_identity_for_explicit_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = profile(tmp.path()).await;
    let (mut request, path) = managed_worktree(&app, tmp.path()).await;
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let thread = request["threadId"].clone();
    let snapshot = || call("thread.read", json!({"threadId":thread}));
    call(
        "turn.start",
        json!({
            "requestId":"downgrade","threadId":thread,"access":"none","prompt":"hello",
            "expectedHeadTurnId":snapshot()["thread"]["turnId"]
        }),
    );
    wait_for(&app, &thread, "completed").await;
    assert!(snapshot()["thread"]["path"].is_null());
    let list = call("worktree.list", json!({"projectId":request["projectId"]}));
    let tree = &list["worktrees"][0];
    assert_eq!(tree["threadId"], thread);
    assert_eq!(tree["state"], "clean");
    assert_ne!(tree["expectedState"], request["expectedState"]);
    request["expectedState"] = tree["expectedState"].clone();
    assert_eq!(call("worktree.remove", request)["ok"], true);
    assert!(!path.exists());
    control.shutdown().await;
}

#[tokio::test]
async fn worktree_removal_requires_a_receipt_before_deleting_the_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = profile(tmp.path()).await;
    let (request, path) = managed_worktree(&app, tmp.path()).await;
    let remove = || app.execute(app.owner, "worktree.remove", request.clone());
    let mut events = app.bus.subscribe();

    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(remove().unwrap_err().code, "internal");
    assert!(events.is_empty());
    assert!(!app.lock().unwrap().has_receipt("owner", "remove").unwrap());
    assert!(
        path.is_dir(),
        "Git removed the worktree before the receipt was reserved"
    );
    assert_eq!(
        fs::read_to_string(path.join("tracked.txt")).unwrap(),
        "baseline\n"
    );

    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    let saved = remove().unwrap();
    assert_eq!(saved["ok"], true);
    assert!(!path.exists());
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == request["projectId"]));
    assert_eq!(remove().unwrap(), saved);
    assert!(events.is_empty());
    control.shutdown().await;
}

#[tokio::test]
async fn worktree_removal_keeps_an_uncertain_receipt_across_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let (runtime, app, control) = profile(tmp.path()).await;
    let (request, path) = managed_worktree(&app, tmp.path()).await;
    // Allocate a distinct inode before removal so a new directory at the
    // old path cannot accidentally reuse the removed checkout's identity.
    let replacement = tmp.path().join("replacement");
    fs::create_dir(&replacement).unwrap();
    fs::write(replacement.join("tracked.txt"), "other data").unwrap();
    let mut events = app.bus.subscribe();
    app.lock().unwrap().fail_receipt_completion().unwrap();
    let result = app.execute(app.owner, "worktree.remove", request.clone());
    assert!(!path.exists());
    assert_eq!(result.unwrap_err().code, "worktree_uncertain");
    assert!(app.lock().unwrap().has_receipt("owner", "remove").unwrap());
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == request["projectId"]));

    fs::rename(replacement, &path).unwrap();
    let assert_unavailable = |app: &Arc<App>| {
        let read = json!({
            "projectId":request["projectId"],"threadId":request["threadId"],"path":"tracked.txt"
        });
        assert_eq!(
            app.execute(app.owner, "file.read", read).unwrap_err().code,
            "checkout_unavailable"
        );
    };
    assert_unavailable(&app);
    assert!(events.is_empty());
    control.shutdown().await;
    drop((runtime, app));

    let (_runtime, app, control) = profile(tmp.path()).await;
    let events = app.bus.subscribe();
    assert!(app.lock().unwrap().has_receipt("owner", "remove").unwrap());
    assert_unavailable(&app);
    let replay = app.execute(app.owner, "worktree.remove", request.clone());
    assert_eq!(replay.unwrap_err().code, "worktree_uncertain");
    let mut changed = request;
    changed["expectedState"] = json!("different");
    let conflict = app.execute(app.owner, "worktree.remove", changed);
    assert_eq!(conflict.unwrap_err().code, "request_conflict");
    assert!(events.is_empty());
    assert_eq!(
        fs::read_to_string(path.join("tracked.txt")).unwrap(),
        "other data"
    );
    control.shutdown().await;
}

#[tokio::test]
async fn failed_detach_restores_all_aliases_before_git_can_remove_the_worktree() {
    let tmp = tempfile::tempdir().unwrap();
    let (_runtime, app, control) = profile(tmp.path()).await;
    let (mut request, path) = managed_worktree(&app, tmp.path()).await;
    let call = |method, params| app.execute(app.owner, method, params).unwrap();
    let owner = request["threadId"].clone();
    let snapshot = |id: &Value| call("thread.read", json!({"threadId":id}));
    let fork = call(
        "thread.fork",
        json!({"requestId":"fork","threadId":owner,"turnId":snapshot(&owner)["thread"]["turnId"]}),
    );
    // The fork inherits the worktree identity. Its first prompt must
    // explicitly request access before the thread can show that path.
    let branch = &fork["threadId"];
    let fresh = snapshot(branch);
    assert!(fresh["thread"]["path"].is_null());
    call(
        "turn.start",
        json!({
            "requestId":"read","threadId":branch,"access":"read","prompt":"hello",
            "expectedHeadTurnId":fresh["thread"]["turnId"]
        }),
    );
    wait_for(&app, branch, "completed").await;
    let list = call("worktree.list", json!({"projectId":request["projectId"]}));
    let tree = &list["worktrees"][0];
    assert_eq!(tree["affectedThreadIds"].as_array().unwrap().len(), 2);
    request["expectedState"] = tree["expectedState"].clone();
    let remove = || app.execute(app.owner, "worktree.remove", request.clone());
    let mut events = app.bus.subscribe();

    // The first binding has been deleted in this transaction. Fail the
    // second so the database must undo the first before releasing the ID.
    app.lock().unwrap().fail_checkout_removal(true).unwrap();
    let error = remove().unwrap_err();
    assert!(path.is_dir(), "Git ran before all aliases were detached");
    assert_eq!(error.code, "internal");
    assert!(events.is_empty());
    assert!(!app.lock().unwrap().has_receipt("owner", "remove").unwrap());
    for thread in [&owner, &fork["threadId"]] {
        assert_eq!(snapshot(thread)["thread"]["path"], json!(path));
        let read = json!({
            "projectId":request["projectId"],"threadId":thread,"path":"tracked.txt"
        });
        assert_eq!(call("file.read", read)["text"], "baseline\n");
    }

    app.lock().unwrap().fail_checkout_removal(false).unwrap();
    assert_eq!(remove().unwrap(), json!({"ok":true}));
    assert!(!path.exists());
    for thread in [&owner, &fork["threadId"]] {
        assert!(snapshot(thread)["thread"]["path"].is_null());
    }
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == request["projectId"]));
    assert!(events.is_empty());
    control.shutdown().await;
}
