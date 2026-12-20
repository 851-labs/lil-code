//! The Git API is exercised through authenticated loopback HTTP. All Git
//! history, user identities, tools and profiles are disposable fixtures.
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::TcpListener,
    task::JoinHandle,
    time::{sleep, timeout},
};

fn git(root: &Path, args: &[&str]) -> String {
    let mut child = Command::new("/usr/bin/git")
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
            "core.fsmonitor=false",
        ])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if args[0] == "fast-import" {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                concat!(
                    "commit refs/heads/main\n",
                    "committer Fixture <fixture@example.invalid> 1000000000 +0000\n",
                    "data 5\nbase\n",
                    "M 100644 inline tracked.txt\ndata 5\nbase\n",
                    "M 100644 inline other.txt\ndata 5\nbase\n\ndone\n"
                )
                .as_bytes(),
            )
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

struct Server {
    _temp: TempDir,
    root: PathBuf,
    task: JoinHandle<()>,
    url: String,
    client: Client,
    token: String,
    project: Value,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    async fn launch(empty: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let root = dir.join("sample project");
        fs::create_dir(&root).unwrap();
        git(
            &root,
            &["init", "--template=", "-q", "--initial-branch=main"],
        );
        if !empty {
            git(&root, &["fast-import", "--quiet", "--done"]);
            git(&root, &["reset", "--hard", "-q", "HEAD"]);
        }
        let (router, token, _) = lil_code_server::open(
            &dir.join("profile"),
            "temporary fixture profile",
            Default::default(),
            Some(([127, 0, 0, 1], 1).into()),
            true,
        )
        .await
        .unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let mut test = Self {
            _temp: temp,
            root,
            task,
            url,
            token,
            project: Value::Null,
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap(),
        };
        test.project = test
            .ok("project.register", json!({"path":test.root,"trusted":true}))
            .await["projectId"]
            .clone();
        test
    }

    async fn send(&self, token: &str, method: &str, mut p: Value) -> (StatusCode, Value) {
        if method.starts_with("git.") && p.get("projectId").is_none() {
            p["projectId"] = self.project.clone();
        }
        if !matches!(
            method,
            "git.status" | "git.branch.list" | "thread.read" | "api.list" | "changes.diff"
        ) && p.get("requestId").is_none()
        {
            p["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let response = self
            .client
            .post(format!("{}/{method}", self.url))
            .bearer_auth(token)
            .json(&p)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    async fn ok(&self, method: &str, p: Value) -> Value {
        let (status, body) = self.send(&self.token, method, p).await;
        assert_eq!(status, StatusCode::OK, "{method}: {body}");
        body
    }

    async fn error(&self, method: &str, p: Value, code: &str) {
        let (status, body) = self.send(&self.token, method, p).await;
        assert!(
            status.is_client_error(),
            "unexpected status for {method}: {status}"
        );
        assert_eq!(body["error"]["code"], code, "{method}: {body}");
    }

    async fn status(&self) -> Value {
        self.ok("git.status", json!({})).await
    }

    async fn write(&self, method: &str, mut p: Value) -> Value {
        p["expectedState"] = self.status().await["state"].clone();
        self.ok(method, p).await
    }
}

fn commit() -> Value {
    json!({"message":"Explicit fixture commit","authorName":"Test Author","authorEmail":"test@example.invalid"})
}

#[tokio::test]
async fn only_selected_paths_are_staged_and_only_the_reviewed_index_is_committed() {
    let s = Server::launch(false).await;
    let root = &s.root;
    let base = s.status().await;
    assert_eq!(base["branch"], "main");
    assert_eq!(base["files"], json!([]));
    fs::write(root.join("tracked.txt"), "first\n").unwrap();
    fs::write(root.join("other.txt"), "other\n").unwrap();
    fs::write(root.join("--all"), "literal\n").unwrap();
    fs::write(root.join(":(glob)*"), "literal\n").unwrap();
    let state = s.status().await["state"].clone();
    let stage = json!({"requestId":"selected","expectedState":state,"paths":["tracked.txt","--all",":(glob)*"]});
    fs::write(root.join("tracked.txt"), "again\n").unwrap();
    s.error("git.stage", stage.clone(), "stale_git_state").await;
    let stage = json!({"expectedState":s.status().await["state"], "requestId":"selected","paths":stage["paths"]});
    s.ok("git.stage", stage.clone()).await;
    s.ok("git.stage", stage).await;
    let review = s.status().await;
    assert!(review["stagedPatch"].as_str().unwrap().contains("+again"));
    assert!(!review["stagedPatch"].as_str().unwrap().contains("+other"));
    assert!(
        review["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "--all" && f["index"] == "A" && f["worktree"].is_null())
    );
    s.write("git.unstage", json!({"paths":["--all",":(glob)*"]}))
        .await;
    assert_eq!(
        git(root, &["diff", "--cached", "--name-only"]),
        "tracked.txt"
    );
    assert_eq!(fs::read_to_string(root.join("--all")).unwrap(), "literal\n");

    let mut p = commit();
    p["expectedState"] = s.status().await["state"].clone();
    fs::write(root.join("tracked.txt"), "later\n").unwrap();
    s.error("git.commit", p.clone(), "stale_git_state").await;
    let review = s.status().await;
    assert!(review["stagedPatch"].as_str().unwrap().contains("+again"));
    assert!(!review["stagedPatch"].as_str().unwrap().contains("+later"));
    p["expectedState"] = review["state"].clone();
    p["requestId"] = json!("reviewed");
    let receipt = s.ok("git.commit", p.clone()).await;
    assert_eq!(receipt, s.ok("git.commit", p.clone()).await);
    assert_eq!(receipt["commit"], git(root, &["rev-parse", "HEAD"]));
    assert_eq!(base["head"], git(root, &["rev-parse", "HEAD^"]));
    assert_eq!(git(root, &["show", "HEAD:tracked.txt"]), "again");
    assert_eq!(git(root, &["show", "HEAD:other.txt"]), "base");
    assert_eq!(
        fs::read_to_string(root.join("tracked.txt")).unwrap(),
        "later\n"
    );
    assert_eq!(
        git(root, &["log", "-1", "--format=%an %ae %s"]),
        "Test Author test@example.invalid Explicit fixture commit"
    );
    p["message"] = json!("changed request");
    s.error("git.commit", p, "request_conflict").await;
}

#[tokio::test]
async fn unborn_index_supports_binary_files_and_refuses_partial_reviews() {
    let s = Server::launch(true).await;
    assert!(s.status().await["head"].is_null());
    fs::write(s.root.join("data.bin"), [0, 1, 2, 255]).unwrap();
    s.write("git.stage", json!({"paths":["data.bin"]})).await;
    s.write("git.unstage", json!({"paths":["data.bin"]})).await;
    assert_eq!(s.status().await["stagedPatch"], "");
    s.write("git.stage", json!({"paths":["data.bin"]})).await;
    assert!(
        s.status().await["stagedPatch"]
            .as_str()
            .unwrap()
            .contains("GIT binary patch")
    );
    s.write("git.commit", commit()).await;
    assert_eq!(s.status().await["files"], json!([]));
    fs::write(s.root.join("large.txt"), "data\n".repeat(130_000)).unwrap();
    s.write("git.stage", json!({"paths":["large.txt"]})).await;
    let large = s.status().await;
    assert_eq!(large["truncated"], true);
    let mut p = commit();
    p["expectedState"] = large["state"].clone();
    s.error("git.commit", p, "review_required").await;
    assert_eq!(git(&s.root, &["rev-list", "--count", "HEAD"]), "1");
}

#[tokio::test]
async fn branches_are_local_and_preserve_dirty_and_ignored_files() {
    let s = Server::launch(false).await;
    let initial = s.status().await;
    for name in ["--orphan", "HEAD", "@{-1}", "../other", "main~"] {
        s.error(
            "git.branch.create",
            json!({"name":name,"expectedState":initial["state"]}),
            "invalid_params",
        )
        .await;
    }
    let input = json!({"name":"topic/nested","expectedState":initial["state"]});
    s.ok("git.branch.create", input.clone()).await;
    s.error("git.branch.switch", input, "stale_git_state").await;
    let list = s.ok("git.branch.list", json!({})).await;
    assert_eq!(list["branch"], "main");
    assert!(list.get("state").is_none());
    assert_eq!(
        list["branches"],
        json!([{"name":"main","head":initial["head"]},{"name":"topic/nested","head":initial["head"]}])
    );
    s.ok(
        "git.branch.switch",
        json!({"name":"topic/nested","expectedState":s.status().await["state"]}),
    )
    .await;
    fs::write(s.root.join("notes"), "branch notes\n").unwrap();
    s.error(
        "git.branch.switch",
        json!({"name":"main","expectedState":s.status().await["state"]}),
        "dirty_checkout",
    )
    .await;
    s.write("git.stage", json!({"paths":["notes"]})).await;
    s.write("git.commit", commit()).await;
    s.write("git.branch.switch", json!({"name":"main"})).await;
    fs::create_dir_all(s.root.join(".git/info")).unwrap();
    fs::write(s.root.join(".git/info/exclude"), "notes\n").unwrap();
    fs::write(s.root.join("notes"), "private notes\n").unwrap();
    assert_eq!(s.status().await["files"], json!([]));
    s.error(
        "git.branch.switch",
        json!({"name":"topic/nested","expectedState":s.status().await["state"]}),
        "switch_failed",
    )
    .await;
    assert_eq!(
        fs::read_to_string(s.root.join("notes")).unwrap(),
        "private notes\n"
    );
    assert_eq!(s.status().await["branch"], "main");
}

#[tokio::test]
async fn scope_requires_a_project_and_mutations_refuse_an_active_edit() {
    let s = Server::launch(false).await;
    s.error("client.issue", json!({"scopes":["git"]}), "invalid_params")
        .await;
    let grant = s
        .ok(
            "client.issue",
            json!({"projectId":s.project,"scopes":["git"]}),
        )
        .await;
    let read = s
        .ok(
            "client.issue",
            json!({"projectId":s.project,"scopes":["read","run"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    assert_eq!(
        s.send(read["token"].as_str().unwrap(), "git.status", json!({}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        s.send(token, "git.status", json!({"projectId":"another"}))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, view) = s.send(token, "git.status", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let create = json!({"name":"topic","expectedState":view["state"]});
    let receipt = s
        .ok(
            "thread.start",
            json!({"projectId":s.project,"agent":"fake","access":"edit","prompt":"wait"}),
        )
        .await;
    let (status, blocked) = s.send(token, "git.branch.create", create.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(blocked["error"]["code"], "busy");
    s.ok("turn.cancel", receipt.clone()).await;
    s.wait(&receipt, "cancelled").await;
    assert_eq!(
        s.send(token, "git.branch.create", create).await.0,
        StatusCode::OK
    );
    s.ok(
        "project.bind",
        json!({"trusted":false,"projectId":s.project,"path":s.root}),
    )
    .await;
    assert!(
        s.send(token, "git.status", json!({}))
            .await
            .0
            .is_client_error()
    );
}

impl Server {
    async fn wait(&self, receipt: &Value, state: &str) -> Value {
        timeout(Duration::from_secs(15), async {
            loop {
                let view = self
                    .ok("thread.read", json!({"threadId":receipt["threadId"]}))
                    .await;
                if view["thread"]["status"] == state {
                    break view["thread"].clone();
                }
                assert!(
                    matches!(
                        view["thread"]["status"].as_str(),
                        Some("running" | "stopping")
                    ),
                    "{view}"
                );
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn detached_thread_changes_are_isolated_and_cannot_reuse_project_state() {
    let s = Server::launch(false).await;
    let receipt = s.ok("thread.start",json!({"projectId":s.project,"location":{"kind":"newWorktree","base":"HEAD"},"agent":"fake","access":"read","prompt":"hello"})).await;
    let thread = s.wait(&receipt, "completed").await;
    let root = Path::new(thread["path"].as_str().unwrap());
    let query = json!({"threadId":receipt["threadId"]});
    let local = s.status().await;
    let detached = s.ok("git.status", query.clone()).await;
    assert_eq!(local["head"], detached["head"]);
    assert!(detached["branch"].is_null());
    assert_ne!(local["state"], detached["state"]);
    let mut p = query.clone();
    p["expectedState"] = local["state"].clone();
    p["name"] = json!("test");
    s.error("git.branch.create", p, "stale_git_state").await;
    fs::remove_file(root.join("tracked.txt")).unwrap();
    let mut p = query.clone();
    p["expectedState"] = s.ok("git.status", query.clone()).await["state"].clone();
    p["paths"] = json!(["tracked.txt"]);
    s.ok("git.stage", p).await;
    let mut p = commit();
    p["threadId"] = receipt["threadId"].clone();
    p["expectedState"] = s.ok("git.status", query.clone()).await["state"].clone();
    let result = s.ok("git.commit", p).await;
    assert_eq!(s.ok("git.status", query).await["head"], result["commit"]);
    assert_eq!(s.status().await["head"], local["head"]);
    assert_eq!(
        fs::read_to_string(s.root.join("tracked.txt")).unwrap(),
        "base\n"
    );
}

#[tokio::test]
async fn hooks_signing_config_and_untrusted_paths_cannot_run_helpers_or_redirect_writes() {
    let s = Server::launch(false).await;
    let root = &s.root;
    let hooks = root.join(".git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    let marker = root.join("ran-helper");
    for hook in [
        "post-checkout",
        "post-index-change",
        "reference-transaction",
        "pre-commit",
        "post-commit",
        "helper",
    ] {
        let path = hooks.join(hook);
        fs::write(
            &path,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    for key in ["core.fsmonitor", "gpg.program", "diff.external"] {
        git(root, &["config", key, ".git/hooks/helper"]);
    }
    git(root, &["config", "commit.gpgSign", "true"]);
    s.write("git.branch.create", json!({"name":"topic"})).await;
    s.write("git.branch.switch", json!({"name":"topic"})).await;
    fs::create_dir(root.join("nested")).unwrap();
    fs::write(root.join("nested/file"), "safe\n").unwrap();
    let state = s.status().await["state"].clone();
    for paths in [
        json!(["."]),
        json!(["nested"]),
        json!(["nested/*"]),
        json!([".git/config"]),
        json!(["nested/file", "../outside"]),
        json!(["nested/file", "nested/file"]),
        json!(["/etc/hosts"]),
    ] {
        s.error(
            "git.stage",
            json!({"paths":paths,"expectedState":state}),
            "invalid_params",
        )
        .await;
    }
    s.write("git.stage", json!({"paths":["nested/file"]})).await;
    s.write("git.commit", commit()).await;
    assert!(!marker.exists());
    git(root, &["config", "filter.bad.clean", ".git/hooks/helper"]);
    s.error("git.status", json!({}), "unsupported_git_config")
        .await;
    git(root, &["config", "--unset", "filter.bad.clean"]);
    let index = root.join(".git/index");
    let backup = root.join(".git/index-backup");
    fs::rename(&index, &backup).unwrap();
    symlink(&backup, &index).unwrap();
    s.error("git.status", json!({}), "git_unavailable").await;
    fs::remove_file(&index).unwrap();
    fs::rename(&backup, &index).unwrap();
    fs::write(
        root.join(".git/MERGE_HEAD"),
        git(root, &["rev-parse", "HEAD"]),
    )
    .unwrap();
    let blocked = s.status().await;
    assert_eq!(blocked["blocked"], true);
    s.error(
        "git.branch.create",
        json!({"name":"unsafe","expectedState":blocked["state"]}),
        "git_blocked",
    )
    .await;
    assert!(!marker.exists());
}

#[tokio::test]
async fn a_changed_index_with_identical_status_invalidates_review_and_bad_identities_fail_closed() {
    let s = Server::launch(false).await;
    fs::write(s.root.join("tracked.txt"), "first\n").unwrap();
    s.write("git.stage", json!({"paths":["tracked.txt"]})).await;
    let reviewed = s.status().await;
    fs::write(s.root.join("tracked.txt"), "other\n").unwrap();
    git(&s.root, &["add", "--", "tracked.txt"]);
    let changed = s.status().await;
    assert_eq!(reviewed["files"], changed["files"]);
    assert_ne!(reviewed["state"], changed["state"]);
    let mut p = commit();
    p["expectedState"] = reviewed["state"].clone();
    s.error("git.commit", p.clone(), "stale_git_state").await;
    p["expectedState"] = changed["state"].clone();
    for (field, bad) in [
        ("authorEmail", "bad\nheader@example.invalid"),
        ("authorName", "A <B>"),
        ("message", "  "),
    ] {
        let mut invalid = p.clone();
        invalid[field] = json!(bad);
        s.error("git.commit", invalid, "invalid_params").await;
    }
    assert_eq!(reviewed["head"], git(&s.root, &["rev-parse", "HEAD"]));
}

#[tokio::test]
async fn plain_folders_and_foreign_metadata_are_never_git_targets() {
    let s = Server::launch(false).await;
    let plain = s.root.join("plain");
    fs::create_dir(&plain).unwrap();
    let project = s
        .ok("project.register", json!({"path":plain,"trusted":true}))
        .await;
    s.error("git.status", project.clone(), "not_git").await;
    symlink(s.root.join(".git"), plain.join(".git")).unwrap();
    s.error("git.status", project.clone(), "git_unavailable")
        .await;
    fs::remove_file(plain.join(".git")).unwrap();
    fs::write(
        plain.join(".git"),
        format!("gitdir: {}\n", s.root.join(".git").display()),
    )
    .unwrap();
    s.error("git.branch.list", project, "git_unavailable").await;
    let dest = s.root.join("outside");
    fs::create_dir(&dest).unwrap();
    symlink(&dest, s.root.join(".git/refs/heads/redirect")).unwrap();
    s.error("git.status", json!({}), "git_unavailable").await;
    assert!(fs::read_dir(&dest).unwrap().next().is_none());
}

#[tokio::test]
async fn a_staged_deletion_and_untracked_replacement_share_one_selectable_row() {
    let s = Server::launch(false).await;
    git(&s.root, &["rm", "--cached", "--", "tracked.txt"]);
    fs::write(s.root.join("tracked.txt"), "replacement\n").unwrap();
    let review = s.status().await;
    assert_eq!(
        review["files"],
        json!([{"path":"tracked.txt","index":"D","worktree":"?"}])
    );
    assert!(
        !review["stagedPatch"]
            .as_str()
            .unwrap()
            .contains("replacement")
    );
    s.write("git.unstage", json!({"paths":["tracked.txt"]}))
        .await;
    let view = s.status().await;
    assert_eq!(
        view["files"],
        json!([{"path":"tracked.txt","index":null,"worktree":"M"}])
    );
    assert_eq!(
        fs::read_to_string(s.root.join("tracked.txt")).unwrap(),
        "replacement\n"
    );
}

#[tokio::test]
async fn protected_working_paths_never_enter_git_and_an_unsafe_index_blocks_commit() {
    let s = Server::launch(false).await;
    let sentinel = "SYNTHETIC-PRIVATE-TEST-DATA";
    let private = [
        ".env.local",
        "auth.json",
        ".lil-restore-temp",
        "id_ed25519",
        "session.json",
    ];
    for name in private {
        fs::write(s.root.join(name), sentinel).unwrap();
    }
    fs::write(s.root.join(".gitignore"), "ordinary\n").unwrap();
    let initial = s.status().await;
    assert_eq!(
        initial["files"],
        json!([{"path":".gitignore","index":null,"worktree":"?"}])
    );
    assert_eq!(initial["blocked"], false);
    for path in private {
        s.error(
            "git.stage",
            json!({"expectedState":initial["state"],"paths":[".gitignore",path]}),
            "invalid_params",
        )
        .await;
    }
    assert!(git(&s.root, &["diff", "--cached", "--name-only"]).is_empty());
    s.write("git.stage", json!({"paths":[".gitignore"]})).await;
    assert!(
        s.status().await["stagedPatch"]
            .as_str()
            .unwrap()
            .contains("ordinary")
    );

    // A local user staged a private file before we inspected the index.
    git(&s.root, &["add", "--", ".env.local"]);
    fs::remove_file(s.root.join(".env.local")).unwrap();
    let view = s.status().await;
    assert_eq!(view["blocked"], true);
    assert_eq!(view["truncated"], true);
    assert_eq!(view["stagedPatch"], "");
    assert!(!view.to_string().contains(sentinel));
    assert!(!view.to_string().contains(".env.local"));
    let mut write = commit();
    write["expectedState"] = view["state"].clone();
    s.error("git.commit", write, "git_blocked").await;
    assert_eq!(initial["head"], git(&s.root, &["rev-parse", "HEAD"]));
}

#[tokio::test]
async fn hardlinks_are_excluded_before_staging_and_after_external_index_changes() {
    let s = Server::launch(false).await;
    let outside = s.root.parent().unwrap().join("fixture");
    fs::write(&outside, "synthetic-private-content").unwrap();
    fs::hard_link(&outside, s.root.join("visible.txt")).unwrap();
    let clean = s.status().await;
    assert_eq!(clean["files"], json!([]));
    s.error(
        "git.stage",
        json!({"expectedState":clean["state"],"paths":["visible.txt"]}),
        "invalid_params",
    )
    .await;
    git(&s.root, &["add", "--", "visible.txt"]);
    let blocked = s.status().await;
    assert_eq!(blocked["blocked"], true);
    assert_eq!(blocked["stagedPatch"], "");
    assert!(!blocked.to_string().contains("synthetic-private-content"));
    let mut write = commit();
    write["expectedState"] = blocked["state"].clone();
    s.error("git.commit", write, "git_blocked").await;
    assert_eq!(git(&s.root, &["rev-parse", "HEAD"]), clean["head"]);
}

#[tokio::test]
async fn selected_blobs_preserve_modes_links_literal_paths_and_git_text_conversion() {
    let s = Server::launch(false).await;
    fs::write(s.root.join(".gitattributes"), "*.txt text eol=lf\n").unwrap();
    fs::write(s.root.join("new.txt"), "line 1\r\nline 2\r\n").unwrap();
    let executable = s.root.join("run");
    fs::write(&executable, "inert fixture").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(
        s.root.parent().unwrap().join("outside"),
        "synthetic-private-data",
    )
    .unwrap();
    symlink("../outside", s.root.join("link")).unwrap();
    fs::write(s.root.join("odd\tfilename"), "literal").unwrap();
    s.write(
        "git.stage",
        json!({"paths":[".gitattributes","new.txt","run","link","odd\tfilename"]}),
    )
    .await;
    let index = git(&s.root, &["ls-files", "--stage"]);
    assert!(
        index
            .lines()
            .any(|line| line.starts_with("100755 ") && line.ends_with("\trun"))
    );
    assert!(
        index
            .lines()
            .any(|line| line.starts_with("120000 ") && line.ends_with("\tlink"))
    );
    assert_eq!(git(&s.root, &["show", ":new.txt"]), "line 1\nline 2");
    assert_eq!(git(&s.root, &["show", ":odd\tfilename"]), "literal");
    assert_eq!(git(&s.root, &["show", ":link"]), "../outside");
    assert!(
        !s.status()
            .await
            .to_string()
            .contains("synthetic-private-data")
    );
}

#[tokio::test]
async fn durable_review_rechecks_links_and_suppresses_new_private_content() {
    let s = Server::launch(false).await;
    for name in ["tracked.txt", ".lil-code-recovery"] {
        let receipt = s
            .ok(
                "thread.start",
                json!({"projectId":s.project,"agent":"fake","access":"edit","prompt":"ask"}),
            )
            .await;
        s.wait(&receipt, "waiting").await;
        let query = json!({"threadId":receipt["threadId"]});
        let approval = s.ok("thread.read", query.clone()).await["pending"][0].clone();
        fs::write(s.root.join(name), "synthetic-change").unwrap();
        s.ok("approval.respond",json!({"threadId":receipt["threadId"],"turnId":receipt["turnId"],"approvalId":approval["approvalId"],"decision":"deny"})).await;
        s.wait(&receipt, "completed").await;
        if name == "tracked.txt" {
            let patch = s.ok("changes.diff", query.clone()).await;
            assert_eq!(patch["available"], true);
            assert!(patch.to_string().contains("synthetic-change"));
            fs::hard_link(
                s.root.join(name),
                s.root.parent().unwrap().join("new-alias"),
            )
            .unwrap();
        }
        let hidden = s.ok("changes.diff", query).await;
        assert_eq!(hidden["available"], false);
        assert_eq!(hidden["files"], json!([]));
        assert!(!hidden.to_string().contains("synthetic-change"));
    }
}
