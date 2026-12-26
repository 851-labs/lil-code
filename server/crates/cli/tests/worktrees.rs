//! Exercise the public wire contract. Only the fake agent sees these temporary
//! projects. Git gets a synthetic history, no inherited config and no remotes.
mod support;
use support::Server;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use reqwest::StatusCode;
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(25);

async fn git(root: &Path, args: &[&str], input: &str) -> String {
    let mut child = Command::new("/usr/bin/git")
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .await
        .unwrap();
    let out = timeout(LIMIT, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

async fn repository(root: &Path) -> String {
    fs::create_dir(root).unwrap();
    git(
        root,
        &["init", "-q", "--template=", "--initial-branch=main"],
        "",
    )
    .await;
    let data = concat!(
        "commit refs/heads/main\n",
        "committer Fixture <fixture@example.invalid> 1000000000 +0000\n",
        "data 5\nbase\n",
        "M 100644 inline tracked.txt\ndata 5\nbase\n",
        "M 100644 inline dirty.txt\ndata 5\nbase\n",
        "M 100644 inline untouched.txt\ndata 5\nbase\n\ndone\n"
    );
    git(root, &["fast-import", "--quiet", "--done"], data).await;
    git(root, &["reset", "--hard", "-q", "HEAD"], "").await;
    git(root, &["rev-parse", "HEAD"], "").await
}

impl Server {
    async fn launch(scratch: &Path) -> Self {
        let mut cmd = Self::command(&scratch.join("profile"));
        cmd.args(["--port", "0"]);
        Self::spawn(cmd, "isolated checkout test profile", LIMIT).await
    }

    async fn shutdown(mut self) {
        timeout(LIMIT, self.child.kill()).await.unwrap().unwrap();
    }

    async fn post(&self, method: &str, mut params: Value, expected: StatusCode) -> Value {
        if !matches!(method, "thread.read" | "changes.diff") {
            params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let response = self.send(&self.owner, method, &params).await;
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        assert_eq!(status, expected, "{method}: {body}");
        body
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        self.post(method, params, StatusCode::OK).await
    }

    async fn conflict(&self, method: &str, params: Value, code: &str) {
        let body = self.post(method, params, StatusCode::CONFLICT).await;
        assert_eq!(body["error"]["code"], code, "{method}: {body}");
    }

    async fn register(&self, path: &Path) -> Value {
        let reply = self
            .ok("project.register", json!({"path":path,"trusted":true}))
            .await;
        reply["projectId"].clone()
    }

    async fn until(&self, receipt: &Value, status: &str) -> Value {
        timeout(LIMIT, async {
            loop {
                let snapshot = self
                    .ok("thread.read", json!({"threadId":receipt["threadId"]}))
                    .await;
                assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
                let state = snapshot["thread"]["status"].as_str().unwrap();
                // The fake agent emits this only after the checkout baseline is ready.
                let ready = status != "running"
                    || snapshot["entries"].as_array().unwrap().iter().any(|item| {
                        item["turnId"] == receipt["turnId"]
                            && item["role"] == "assistant"
                            && item["text"] == "waiting"
                    });
                if state == status && ready {
                    return snapshot;
                }
                assert!(
                    matches!(state, "running" | "stopping"),
                    "expected {status}: {snapshot}"
                );
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {status} on {receipt}"))
    }

    async fn cancel(&self, receipt: &Value) {
        self.ok("turn.cancel", receipt.clone()).await;
        self.until(receipt, "cancelled").await;
    }
}

fn edit(project: &Value, base: Option<&str>) -> Value {
    let location = match base {
        Some(base) => json!({"kind":"newWorktree","base":base}),
        None => json!({"kind":"local"}),
    };
    json!({"projectId":project,"agent":"fake","access":"edit","prompt":"wait","location":location})
}

fn follow(receipt: &Value) -> Value {
    json!({"threadId":receipt["threadId"],"prompt":"follow up"})
}

fn checkout(snapshot: &Value) -> PathBuf {
    let path = PathBuf::from(snapshot["thread"]["path"].as_str().unwrap());
    assert_eq!(path.canonicalize().unwrap(), path);
    path
}

#[tokio::test]
async fn local_cancel_saves_only_turn_changes_and_withholds_already_dirty_content() {
    let scratch = tempdir().unwrap();
    let root = scratch.path().canonicalize().unwrap().join("my project");
    repository(&root).await;
    fs::write(root.join("dirty.txt"), "private before\n").unwrap();
    fs::write(root.join("binary.bin"), b"private\0original").unwrap();
    fs::write(root.join("untouched.txt"), "private untouched\n").unwrap();
    fs::write(root.join("notes.txt"), "private untracked\n").unwrap();

    let server = Server::launch(scratch.path()).await;
    let project = server.register(&root).await;
    let turn = server.ok("thread.start", edit(&project, None)).await;
    let snapshot = server.until(&turn, "running").await;
    assert_eq!(checkout(&snapshot), root);
    assert_eq!(snapshot["thread"]["location"], json!({"kind":"local"}));
    fs::write(root.join("tracked.txt"), "turn edit\n").unwrap();
    fs::write(root.join("new file.txt"), "turn addition\n").unwrap();
    fs::write(root.join("dirty.txt"), "private before\nturn amendment\n").unwrap();
    fs::write(root.join("binary.bin"), b"private\0changed").unwrap();
    server.cancel(&turn).await;

    let patch = server.ok("changes.diff", turn.clone()).await;
    assert_eq!(patch["available"], true);
    assert_eq!(patch["ownerId"], snapshot["thread"]["ownerId"]);
    assert_eq!(patch["turnId"], turn["turnId"]);
    assert_eq!(patch["threadId"], turn["threadId"]);
    assert_eq!(patch["preexisting"], json!(["binary.bin", "dirty.txt"]));
    let files = patch["files"].as_array().unwrap();
    assert_eq!(files.len(), 4, "{patch}");
    let file = |name: &str| files.iter().find(|f| f["path"] == name).unwrap();
    assert_eq!(file("tracked.txt")["status"], "modified");
    assert!(
        file("tracked.txt")["patch"]
            .as_str()
            .unwrap()
            .contains("+turn edit")
    );
    assert_eq!(file("new file.txt")["status"], "untracked");
    assert!(
        file("new file.txt")["patch"]
            .as_str()
            .unwrap()
            .contains("+turn addition")
    );
    let delta = file("dirty.txt")["patch"].as_str().unwrap();
    assert!(delta.contains("+turn amendment"));
    assert!(!delta.contains("-base"));
    assert_eq!(file("dirty.txt")["truncated"], false);
    assert_eq!(file("binary.bin")["patch"], "");
    assert_eq!(file("binary.bin")["truncated"], true);
    assert!(!patch.to_string().contains("private"));
    assert_eq!(
        fs::read_to_string(root.join("untouched.txt")).unwrap(),
        "private untouched\n"
    );

    // A later turn must not inherit the first turn's edits as new changes.
    let second = server.ok("turn.start", follow(&turn)).await;
    server.until(&second, "completed").await;
    let latest = server
        .ok("changes.diff", json!({"threadId":turn["threadId"]}))
        .await;
    assert_eq!(latest["turnId"], second["turnId"]);
    assert_eq!(latest["available"], true);
    assert_eq!(latest["files"], json!([]));
    server.shutdown().await;
    fs::rename(&root, scratch.path().join("moved")).unwrap();
    let server = Server::launch(scratch.path()).await;
    assert_eq!(server.ok("changes.diff", turn.clone()).await, patch);
    server
        .conflict("turn.start", follow(&turn), "checkout_unavailable")
        .await;
    // A new folder under a formerly trusted name has a different identity.
    fs::create_dir(&root).unwrap();
    server
        .conflict("thread.start", edit(&project, None), "checkout_unavailable")
        .await;
    server
        .conflict("turn.start", follow(&turn), "checkout_unavailable")
        .await;
    server.shutdown().await;
}

#[tokio::test]
async fn overlapping_edit_roots_exclude_each_other_and_plain_folders_have_no_patch() {
    let scratch = tempdir().unwrap();
    let outer = scratch.path().join("outer");
    let inner = outer.join("inner");
    fs::create_dir_all(&inner).unwrap();
    let server = Server::launch(scratch.path()).await;
    let parent = server.register(&outer).await;
    let child = server.register(&inner).await;

    for (owner, other) in [(&parent, &child), (&child, &parent)] {
        let turn = server.ok("thread.start", edit(owner, None)).await;
        server.until(&turn, "running").await;
        server
            .conflict("thread.start", edit(owner, None), "busy")
            .await;
        server
            .conflict("thread.start", edit(other, None), "busy")
            .await;
        server.cancel(&turn).await;
        let patch = server.ok("changes.diff", turn).await;
        assert_eq!(patch["available"], false);
        assert_eq!(patch["files"], json!([]));
    }
    server.shutdown().await;
}

#[tokio::test]
async fn parallel_worktrees_stay_isolated_and_rebinding_fences_existing_threads() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let root = dir.join("project");
    let head = repository(&root).await;
    fs::write(root.join("tracked.txt"), "local draft\n").unwrap();
    fs::write(root.join("untracked"), "local only\n").unwrap();
    let replacement = dir.join("different project");
    repository(&replacement).await;
    let server = Server::launch(&dir).await;
    let project = server.register(&root).await;
    let local = server.ok("thread.start", edit(&project, None)).await;
    server.until(&local, "running").await;
    let (first, second) = tokio::join!(
        server.ok("thread.start", edit(&project, Some("main"))),
        server.ok("thread.start", edit(&project, Some("main")))
    );
    let (a, b) = tokio::join!(
        server.until(&first, "running"),
        server.until(&second, "running")
    );
    let (left, right) = (checkout(&a), checkout(&b));
    assert_ne!(left, right);
    for (snapshot, path) in [(&a, &left), (&b, &right)] {
        assert!(path.starts_with(&dir) && !path.starts_with(&root));
        assert_eq!(
            snapshot["thread"]["location"],
            json!({"kind":"newWorktree","base":"main"})
        );
        assert_eq!(snapshot["thread"]["baseCommit"], head);
        assert!(path.join(".git").is_file());
        assert_eq!(
            fs::read_to_string(path.join("tracked.txt")).unwrap(),
            "base\n"
        );
        assert!(!path.join("untracked").exists());
    }
    let rebind = json!({"projectId":project,"path":replacement,"trusted":true});
    server
        .conflict("project.bind", rebind.clone(), "busy")
        .await;
    fs::write(left.join("tracked.txt"), "left edit\n").unwrap();
    assert_eq!(
        fs::read_to_string(right.join("tracked.txt")).unwrap(),
        "base\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt")).unwrap(),
        "local draft\n"
    );
    tokio::join!(
        server.cancel(&first),
        server.cancel(&second),
        server.cancel(&local)
    );

    let patch = server.ok("changes.diff", first.clone()).await;
    assert_eq!(patch["available"], true);
    assert!(
        patch["files"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("+left edit")
    );
    let unchanged = server.ok("changes.diff", second.clone()).await;
    assert_eq!(unchanged["available"], true);
    assert_eq!(unchanged["files"], json!([]));
    fs::rename(&left, dir.join("detached")).unwrap();
    assert_eq!(server.ok("changes.diff", first.clone()).await, patch);
    server
        .conflict("turn.start", follow(&first), "checkout_unavailable")
        .await;
    fs::create_dir(&left).unwrap();
    server
        .conflict("turn.start", follow(&first), "checkout_unavailable")
        .await;

    let next = server.ok("turn.start", follow(&second)).await;
    let done = server.until(&next, "completed").await;
    assert_eq!(checkout(&done), right);
    assert_eq!(done["thread"]["baseCommit"], head);

    // Both original folders still exist, yet neither belongs to this binding.
    server.ok("project.bind", rebind).await;
    for old in [&local, &second] {
        server
            .conflict("turn.start", follow(old), "checkout_unavailable")
            .await;
    }
    let fresh = server.ok("thread.start", edit(&project, None)).await;
    assert_eq!(
        checkout(&server.until(&fresh, "running").await),
        replacement
    );
    server.cancel(&fresh).await;
    server.shutdown().await;
}

#[tokio::test]
async fn worktree_access_is_explicit_and_cannot_follow_a_rebind_after_downgrade() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let root = dir.join("source");
    repository(&root).await;
    let other = dir.join("replacement");
    repository(&other).await;
    let server = Server::launch(&dir).await;
    let project = server.register(&root).await;
    let mut start = json!({
        "projectId":project,"agent":"fake","prompt":"hello",
        "location":{"kind":"newWorktree","base":"main"}
    });
    let denied = server
        .post("thread.start", start.clone(), StatusCode::BAD_REQUEST)
        .await;
    assert_eq!(denied["error"]["code"], "invalid_params");
    start["access"] = json!("read");
    let first = server.ok("thread.start", start).await;
    let path = checkout(&server.until(&first, "completed").await);

    let mut lower = follow(&first);
    lower["access"] = json!("none");
    lower["expectedHeadTurnId"] = first["turnId"].clone();
    let chat = server.ok("turn.start", lower).await;
    let view = server.until(&chat, "completed").await;
    assert!(view["thread"]["path"].is_null());
    let bind = |folder: &Path| json!({"projectId":project,"path":folder,"trusted":true});
    server.ok("project.bind", bind(&other)).await;
    let mut resume = follow(&chat);
    resume["access"] = json!("read");
    resume["expectedHeadTurnId"] = chat["turnId"].clone();
    server
        .conflict("turn.start", resume.clone(), "checkout_unavailable")
        .await;
    server.ok("project.bind", bind(&root)).await;
    let restored = server.ok("turn.start", resume).await;
    assert_eq!(checkout(&server.until(&restored, "completed").await), path);
    server.shutdown().await;
}

#[tokio::test]
async fn failed_worktree_setup_never_runs_the_agent_in_the_original_project() {
    let scratch = tempdir().unwrap();
    let dir = scratch.path().canonicalize().unwrap();
    let repo = dir.join("repo");
    repository(&repo).await;
    let plain = dir.join("plain");
    fs::create_dir(&plain).unwrap();
    let server = Server::launch(&dir).await;
    for (root, base) in [(&repo, "missing-ref"), (&plain, "main")] {
        let project = server.register(root).await;
        let mut params = edit(&project, Some(base));
        // The fake agent would echo this immediately if execution fell back.
        params["prompt"] = json!("must not run");
        let turn = server.ok("thread.start", params).await;
        let snapshot = server.until(&turn, "failed").await;
        assert_eq!(snapshot["turns"][0]["error"], "invalid_params");
        assert!(snapshot["thread"]["baseCommit"].is_null());
        assert_ne!(snapshot["thread"]["path"], json!(root));
        assert!(
            snapshot["entries"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["role"] == "user")
        );
        let patch = server.ok("changes.diff", turn.clone()).await;
        assert_eq!(patch["available"], false);
        server
            .conflict("turn.start", follow(&turn), "checkout_unavailable")
            .await;
    }
    server.shutdown().await;
}
