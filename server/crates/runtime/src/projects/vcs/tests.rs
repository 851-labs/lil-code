//! Exercise real Git writes with receipt failures isolated to one offline profile.
use crate::{App, Change, Control, Kind, Providers, Runtime, open};
use lil_code_store::testing::Faults;
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Stdio},
    sync::Arc,
};

async fn offline(root: &Path) -> (Runtime, Arc<App>, Control) {
    let (runtime, _, control) = open(
        &root.join("profile"),
        "isolated git receipt test",
        Providers::default(),
        Some(([127, 0, 0, 1], 8765).into()),
        true,
    )
    .await
    .unwrap();
    (runtime, control.app(), control)
}

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .current_dir(root.join("checkout"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn register(app: &Arc<App>, root: &Path) -> Value {
    let path = root.join("checkout");
    fs::create_dir(&path).unwrap();
    git(
        root,
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    fs::write(path.join("draft.txt"), "reviewed\n").unwrap();
    app.execute(
        app.owner,
        "project.register",
        json!({"requestId":"register","path":path,"trusted":true}),
    )
    .unwrap()["projectId"]
        .clone()
}

fn selection(app: &Arc<App>, project: &Value, request: &str) -> Value {
    let status = app
        .execute(app.owner, "git.status", json!({"projectId":project}))
        .unwrap();
    json!({
        "requestId":request, "projectId":project,
        "paths":["draft.txt"], "expectedState":status["state"]
    })
}

#[tokio::test]
async fn failed_stage_reservation_leaves_the_index_and_request_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (_runtime, app, control) = offline(root).await;
    let project = register(&app, root);
    let request = selection(&app, &project, "stage");
    let stage = || app.execute(app.owner, "git.stage", request.clone());
    let index = || git(root, &["ls-files", "--stage"]);
    let before = index();
    let mut events = app.bus.subscribe();

    app.lock().unwrap().fail_receipt_writes(true).unwrap();
    assert_eq!(stage().unwrap_err().code, "internal");
    assert!(!app.lock().unwrap().has_receipt("owner", "stage").unwrap());
    assert!(events.is_empty());
    assert_eq!(index(), before);

    app.lock().unwrap().fail_receipt_writes(false).unwrap();
    let ack = stage().unwrap();
    assert_eq!(ack, json!({"ok":true}));
    assert_eq!(git(root, &["show", ":draft.txt"]), "reviewed\n");
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == project));

    // Restore the reviewed state so only the receipt can prevent another write.
    git(root, &["update-index", "--force-remove", "--", "draft.txt"]);
    assert_eq!(selection(&app, &project, "stage"), request);
    assert_eq!(stage().unwrap(), ack);
    assert_eq!(index(), before);
    assert!(events.is_empty());
    control.shutdown().await;
}

#[tokio::test]
async fn unconfirmed_unstage_is_visible_and_never_repeated_after_restart() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (runtime, app, control) = offline(root).await;
    let project = register(&app, root);
    git(root, &["add", "--", "draft.txt"]);
    let request = selection(&app, &project, "unstage");
    let mut events = app.bus.subscribe();

    app.lock().unwrap().fail_receipt_completion().unwrap();
    let result = app.execute(app.owner, "git.unstage", request.clone());
    assert_eq!(git(root, &["ls-files", "--stage"]), "");
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if id == project));
    let error = result.unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::Conflict, "git_uncertain"));
    assert!(app.lock().unwrap().has_receipt("owner", "unstage").unwrap());
    control.shutdown().await;
    drop((runtime, app));

    // An external editor has staged the same bytes again. The old state token
    // is valid, so a missing reservation would allow the retry to remove them.
    git(root, &["add", "--", "draft.txt"]);
    let (_runtime, app, control) = offline(root).await;
    assert_eq!(selection(&app, &project, "unstage"), request);
    let events = app.bus.subscribe();
    let error = app.execute(app.owner, "git.unstage", request).unwrap_err();
    assert_eq!((error.kind, error.code), (Kind::Conflict, "git_uncertain"));
    assert_eq!(git(root, &["show", ":draft.txt"]), "reviewed\n");
    assert!(events.is_empty());
    control.shutdown().await;
}

#[tokio::test]
async fn a_failed_git_inspection_releases_the_request_for_retry() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let (_runtime, app, control) = offline(root).await;
    let project = register(&app, root);
    let input = selection(&app, &project, "review");
    let stage = || app.execute(app.owner, "git.stage", input.clone());
    let index = root.join("checkout/.git/index");
    let events = app.bus.subscribe();
    assert!(!index.exists());

    fs::write(&index, b"incomplete index").unwrap();
    assert_eq!(stage().unwrap_err().code, "git_unavailable");
    assert!(events.is_empty());
    assert!(!app.lock().unwrap().has_receipt("owner", "review").unwrap());

    fs::remove_file(index).unwrap();
    assert_eq!(stage().unwrap(), json!({"ok":true}));
    assert_eq!(git(root, &["show", ":draft.txt"]), "reviewed\n");
    control.shutdown().await;
}
