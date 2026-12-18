//! Owner-only checkout effects, exercised through the public API. All Git
//! history, user identities, projects, profiles and requests are disposable.
use lil_code_server::Control;
use reqwest::Client;
use serde_json::{Value as V, json};
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use tempfile::TempDir;
use tokio::{
    net::TcpListener,
    task::JoinHandle,
    time::{sleep, timeout},
};
use uuid::Uuid;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("/usr/bin/git")
        .env_clear()
        .current_dir(dir)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim_end().into()
}

fn repo() -> (TempDir, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("project");
    fs::create_dir_all(root.join("src")).unwrap();
    git(
        &root,
        &["init", "-q", "--template=", "--initial-branch=main"],
    );
    fs::write(root.join("main.txt"), "baseline\n").unwrap();
    fs::write(root.join("src/child.txt"), "child\n").unwrap();
    fs::write(root.join(".gitignore"), "ignored\n").unwrap();
    git(
        &root,
        &["add", "--", "main.txt", "src/child.txt", ".gitignore"],
    );
    git(&root, &["commit", "-qm", "sample"]);
    (temp, root)
}

struct Api {
    client: Client,
    base: String,
    token: String,
    control: Control,
    server: JoinHandle<()>,
}
impl Api {
    async fn start(temp: &TempDir) -> Self {
        let (router, token, control) = lil_code_server::open(
            &temp.path().join("profile"),
            "isolated restore profile",
            Default::default(),
            None,
            false,
        )
        .await
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap();
        Self {
            client,
            base,
            token,
            control,
            server,
        }
    }
    async fn stop(self) {
        self.control.shutdown().await;
        self.server.abort();
        let _ = self.server.await;
        drop(self.client);
        sleep(Duration::from_millis(40)).await;
    }
    async fn call(&self, method: &str, mut params: V) -> V {
        if params.get("requestId").is_none()
            && !matches!(
                method,
                "worktree.list" | "changes.preview" | "thread.read" | "changes.diff"
            )
        {
            params["requestId"] = json!(Uuid::new_v4().to_string());
        }
        let reply = self
            .client
            .post(format!("{}/{method}", self.base))
            .bearer_auth(&self.token)
            .json(&params)
            .send()
            .await
            .unwrap();
        reply.json().await.unwrap()
    }
    async fn ok(&self, method: &str, params: V) -> V {
        let body = self.call(method, params).await;
        assert!(body.get("error").is_none(), "{method} failed: {body}");
        body
    }
    async fn error(&self, method: &str, params: V) -> V {
        let body = self.call(method, params).await;
        assert!(
            body["error"]["code"].is_string(),
            "unexpected success for {method}"
        );
        body["error"]["code"].clone()
    }
    async fn register(&self, root: &Path) -> V {
        self.ok("project.register", json!({"path":root,"trusted":true}))
            .await["projectId"]
            .clone()
    }
    async fn edit(&self, project: &V, worktree: bool) -> (V, PathBuf) {
        let location = if worktree {
            json!({"kind":"newWorktree","base":"HEAD"})
        } else {
            json!({"kind":"local"})
        };
        let turn=self.ok("thread.start",json!({"projectId":project,"agent":"fake","access":"edit","prompt":"ask","location":location})).await;
        let state = self.until(&turn, "waiting").await;
        (
            turn,
            PathBuf::from(state["thread"]["path"].as_str().unwrap()),
        )
    }
    async fn until(&self, turn: &V, status: &str) -> V {
        timeout(Duration::from_secs(20), async {
            loop {
                let r = self
                    .ok("thread.read", json!({"threadId":turn["threadId"]}))
                    .await;
                if r["thread"]["status"] == status {
                    return r;
                }
                assert_ne!(r["thread"]["status"], "failed", "turn failed");
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    }
    async fn cancel(&self, turn: &V) {
        self.ok("turn.cancel", turn.clone()).await;
        self.until(turn, "cancelled").await;
    }
    async fn entry(&self, project: &V) -> V {
        let trees = self.ok("worktree.list", json!({"projectId":project})).await;
        assert_eq!(trees["worktrees"].as_array().unwrap().len(), 1);
        trees["worktrees"][0].clone()
    }
}

fn input(project: &V, turn: &V, path: &str) -> V {
    json!({"projectId":project,"threadId":turn["threadId"],"turnId":turn["turnId"],"path":path})
}
async fn restore(api: &Api, project: &V, turn: &V, path: &str, action: &str) -> V {
    let mut p = input(project, turn, path);
    let preview = api.ok("changes.preview", p.clone()).await;
    assert_eq!(preview["action"], action);
    assert_eq!(preview["change"]["path"], path);
    p["expectedState"] = preview["expectedState"].clone();
    p["requestId"] = json!(Uuid::new_v4().to_string());
    p
}

#[tokio::test]
async fn restore_exact_text_keeps_prior_work_and_replays_one_receipt_after_restart() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    fs::write(root.join("main.txt"), "staged\n").unwrap();
    git(&root, &["add", "--", "main.txt"]);
    fs::write(
        root.join("main.txt"),
        "older draft\nunrelated\nline two\nlast",
    )
    .unwrap();
    let (turn, _) = api.edit(&project, false).await;
    fs::write(root.join("main.txt"), "agent\nunrelated\nline two\nplus").unwrap();
    fs::write(root.join("new file.txt"), "new\n").unwrap();
    fs::remove_file(root.join("src/child.txt")).unwrap();
    api.cancel(&turn).await;
    let undo = restore(&api, &project, &turn, "main.txt", "replace").await;
    let recreate = restore(&api, &project, &turn, "src/child.txt", "recreate").await;
    let remove = restore(&api, &project, &turn, "new file.txt", "remove").await;
    assert!(
        !api.ok("changes.preview", input(&project, &turn, "main.txt"))
            .await
            .to_string()
            .contains("unrelated")
    );
    api.ok("changes.restore", undo.clone()).await;
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "older draft\nunrelated\nline two\nlast"
    );
    assert_eq!(git(&root, &["show", ":main.txt"]), "staged");
    fs::write(root.join("main.txt"), "next draft\n").unwrap();
    api.stop().await;
    let api = Api::start(&temp).await;
    api.ok("changes.restore", undo).await;
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "next draft\n"
    );
    api.ok("changes.restore", recreate).await;
    assert_eq!(
        fs::read_to_string(root.join("src/child.txt")).unwrap(),
        "child\n"
    );
    api.ok("changes.restore", remove).await;
    assert!(!root.join("new file.txt").exists());
    assert_eq!(git(&root, &["show", ":main.txt"]), "staged");
    api.stop().await;
}

#[tokio::test]
async fn saved_previews_cannot_undo_editor_replacements_while_the_server_is_offline() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let (turn, _) = api.edit(&project, false).await;
    fs::write(root.join("main.txt"), "agent\n").unwrap();
    fs::write(root.join("new.txt"), "added\n").unwrap();
    fs::remove_file(root.join("src/child.txt")).unwrap();
    api.cancel(&turn).await;
    let previews = [
        restore(&api, &project, &turn, "main.txt", "replace").await,
        restore(&api, &project, &turn, "new.txt", "remove").await,
        restore(&api, &project, &turn, "src/child.txt", "recreate").await,
    ];
    api.stop().await;

    // Editors often rename a temporary file over the original. Even a save
    // with identical bytes is a different file and invalidates a removal.
    let saves = [
        ("main.txt", "draft\n"),
        ("new.txt", "added\n"),
        ("src/child.txt", "recovered\n"),
    ];
    for (name, text) in saves {
        fs::write(root.join(".saving"), text).unwrap();
        fs::rename(root.join(".saving"), root.join(name)).unwrap();
    }
    fs::write(root.join("notes"), "keep\n").unwrap();
    let before = git(&root, &["status", "--porcelain", "--untracked-files=all"]);

    let api = Api::start(&temp).await;
    for preview in previews {
        assert_eq!(api.error("changes.restore", preview).await, "stale_state");
    }
    for (name, text) in saves {
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), text);
    }
    assert_eq!(fs::read_to_string(root.join("notes")).unwrap(), "keep\n");
    assert_eq!(
        git(&root, &["status", "--porcelain", "--untracked-files=all"]),
        before
    );
    api.stop().await;
}

#[tokio::test]
async fn reject_stale_index_text_directory_redirects_and_unverified_preimages() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let (turn, _) = api.edit(&project, false).await;
    fs::write(root.join("main.txt"), "changed\n").unwrap();
    fs::write(root.join("src/child.txt"), "new\n").unwrap();
    fs::write(root.join("binary"), b"a\0b").unwrap();
    fs::write(root.join("large"), "a".repeat(100 * 1024)).unwrap();
    fs::write(root.join(".env"), "synthetic\n").unwrap();
    fs::write(root.join("auth.json"), "synthetic\n").unwrap();
    api.cancel(&turn).await;
    let report = api.ok("changes.diff", turn.clone()).await;
    assert_eq!(report["omitted"], true);
    for private in [".env", "auth.json", "synthetic"] {
        assert!(!report.to_string().contains(private));
    }
    for bad in [
        "binary",
        "large",
        ".env",
        "auth.json",
        "../main.txt",
        ".git/HEAD",
    ] {
        api.error("changes.preview", input(&project, &turn, bad))
            .await;
    }
    let change = restore(&api, &project, &turn, "main.txt", "replace").await;
    let child = restore(&api, &project, &turn, "src/child.txt", "replace").await;
    let mut wrong = change.clone();
    wrong["expectedState"] = child["expectedState"].clone();
    assert_eq!(api.error("changes.restore", wrong).await, "stale_state");
    git(&root, &["add", "--", "main.txt"]);
    assert_eq!(
        api.error("changes.restore", change.clone()).await,
        "stale_state"
    );
    git(&root, &["restore", "--staged", "--", "main.txt"]);
    fs::write(root.join("main.txt"), "manual edit\n").unwrap();
    assert_eq!(api.error("changes.restore", change).await, "stale_state");
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "manual edit\n"
    );
    fs::rename(root.join("src"), root.join("renamed")).unwrap();
    symlink(root.join("renamed"), root.join("src")).unwrap();
    api.error("changes.restore", child.clone()).await;
    fs::remove_file(root.join("src")).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::hard_link(root.join("renamed/child.txt"), root.join("src/child.txt")).unwrap();
    api.error("changes.restore", child).await;
    assert_eq!(
        fs::read_to_string(root.join("renamed/child.txt")).unwrap(),
        "new\n"
    );
    api.stop().await;
}

#[tokio::test]
async fn cleanup_removes_only_clean_detached_owned_worktree_and_preserves_history() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let personal = temp.path().join("user-worktree");
    git(
        &root,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            "--",
            personal.to_str().unwrap(),
            "HEAD",
        ],
    );
    let (turn, path) = api.edit(&project, true).await;
    let mut args = json!({"requestId":"remove","projectId":project,"threadId":turn["threadId"],"expectedState":"fake"});
    assert_eq!(api.entry(&project).await["state"], "busy");
    assert_eq!(api.error("worktree.remove", args.clone()).await, "busy");
    api.cancel(&turn).await;
    let clean = api.entry(&project).await;
    assert_eq!(clean["state"], "clean");
    assert_eq!(
        api.error("worktree.remove", args.clone()).await,
        "stale_state"
    );
    args["expectedState"] = clean["expectedState"].clone();
    for name in ["ignored", "untracked", "main.txt"] {
        fs::write(path.join(name), "mine\n").unwrap();
        api.error("worktree.remove", args.clone()).await;
        assert_eq!(fs::read_to_string(path.join(name)).unwrap(), "mine\n");
        if name == "main.txt" {
            fs::write(path.join(name), "baseline\n").unwrap();
        } else {
            fs::remove_file(path.join(name)).unwrap();
        }
    }
    let lock = root
        .join(".git/worktrees")
        .join(turn["threadId"].as_str().unwrap())
        .join("HEAD.lock");
    fs::write(&lock, "held").unwrap();
    api.error("worktree.remove", args.clone()).await;
    assert_eq!(fs::read_to_string(&lock).unwrap(), "held");
    fs::remove_file(lock).unwrap();
    fs::create_dir(path.join("empty")).unwrap();
    api.error("worktree.remove", args.clone()).await;
    fs::remove_dir(path.join("empty")).unwrap();
    git(&path, &["update-index", "--assume-unchanged", "main.txt"]);
    api.error("worktree.remove", args.clone()).await;
    git(
        &path,
        &["update-index", "--no-assume-unchanged", "main.txt"],
    );
    api.ok("worktree.remove", args.clone()).await;
    api.ok("worktree.remove", args).await;
    assert!(!path.exists());
    assert!(personal.join("main.txt").exists());
    assert!(root.join("main.txt").exists());
    assert_eq!(
        api.ok("worktree.list", json!({"projectId":project})).await["worktrees"],
        json!([])
    );
    let snapshot = api.until(&turn, "cancelled").await;
    assert!(snapshot["thread"]["path"].is_null());
    assert!(!snapshot["items"].as_array().unwrap().is_empty());
    api.stop().await;
}

#[tokio::test]
async fn cleanup_refuses_altered_admin_links_and_past_detached_commits() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let (turn, path) = api.edit(&project, true).await;
    api.cancel(&turn).await;
    let clean = api.entry(&project).await;
    let args = json!({"projectId":project,"threadId":turn["threadId"],"expectedState":clean["expectedState"]});
    let pointer = path.join(".git");
    let original = fs::read(&pointer).unwrap();
    fs::write(&pointer, "gitdir: ../foreign\n").unwrap();
    api.error("worktree.remove", args.clone()).await;
    fs::write(&pointer, original).unwrap();
    git(&path, &["commit", "--allow-empty", "-qm", "private work"]);
    api.error("worktree.remove", args.clone()).await;
    git(&path, &["checkout", "--detach", "-q", "HEAD^"]);
    api.error("worktree.remove", args).await;
    assert!(path.join("main.txt").exists());
    api.stop().await;
}

#[tokio::test]
async fn git_grants_cannot_cross_projects_or_erase_local_checkouts() {
    let (temp, root) = repo();
    let mut api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let other = temp.path().join("another");
    fs::create_dir(&other).unwrap();
    let second = api.register(&other).await;
    let (turn, _) = api.edit(&project, false).await;
    fs::write(root.join("main.txt"), "replacement\n").unwrap();
    api.cancel(&turn).await;
    let change = restore(&api, &project, &turn, "main.txt", "replace").await;
    api.error(
        "worktree.remove",
        json!({"projectId":project,"threadId":turn["threadId"],"expectedState":"invalid"}),
    )
    .await;
    api.error("client.issue", json!({"scopes":["git"]})).await;
    let owner = api.token.clone();
    for (scope, pid) in [("read", &project), ("git", &second)] {
        let token = api
            .ok("client.issue", json!({"scopes":[scope],"projectId":pid}))
            .await;
        api.token = token["token"].as_str().unwrap().into();
        api.error("changes.preview", input(&project, &turn, "main.txt"))
            .await;
        api.error("changes.restore", change.clone()).await;
        api.error("worktree.list", json!({"projectId":project}))
            .await;
        api.token = owner.clone();
    }
    let token = api
        .ok(
            "client.issue",
            json!({"scopes":["git"],"projectId":project}),
        )
        .await;
    api.token = token["token"].as_str().unwrap().into();
    api.ok("changes.restore", change).await;
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "baseline\n"
    );
    api.stop().await;
}

#[tokio::test]
async fn return_early_if_another_turn_starts_or_a_deleted_file_reappears() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let (turn, _) = api.edit(&project, false).await;
    fs::remove_file(root.join("main.txt")).unwrap();
    api.cancel(&turn).await;
    let old = restore(&api, &project, &turn, "main.txt", "recreate").await;
    let next = api
        .ok(
            "turn.start",
            json!({"threadId":turn["threadId"],"prompt":"ask"}),
        )
        .await;
    api.until(&next, "waiting").await;
    api.error("changes.restore", old.clone()).await;
    api.cancel(&next).await;
    assert_eq!(api.error("changes.restore", old).await, "stale_state");
    let new = restore(&api, &project, &turn, "main.txt", "recreate").await;
    fs::write(root.join("main.txt"), "do not replace").unwrap();
    api.error("changes.restore", new).await;
    assert_eq!(
        fs::read_to_string(root.join("main.txt")).unwrap(),
        "do not replace"
    );
    api.stop().await;
}

#[tokio::test]
async fn a_shared_worktree_needs_a_fresh_preview_and_releases_every_alias() {
    let (temp, root) = repo();
    let api = Api::start(&temp).await;
    let project = api.register(&root).await;
    let (turn, path) = api.edit(&project, true).await;
    api.cancel(&turn).await;
    let first = api.entry(&project).await;
    let mut remove = json!({"projectId":project,"threadId":turn["threadId"],"expectedState":first["expectedState"]});
    let branch = api.ok("thread.fork", turn.clone()).await;
    assert_eq!(
        api.error("worktree.remove", remove.clone()).await,
        "stale_state"
    );
    assert!(path.exists());
    let current = api.entry(&project).await;
    let affected = current["affectedThreadIds"].as_array().unwrap();
    assert_eq!(affected.len(), 2);
    for thread in [&branch, &turn] {
        assert!(affected.contains(&thread["threadId"]));
    }
    remove["expectedState"] = current["expectedState"].clone();
    api.ok("worktree.remove", remove).await;
    assert!(!path.exists());
    for thread in [&branch, &turn] {
        let after = api.until(thread, "cancelled").await;
        assert!(after["thread"]["path"].is_null());
        assert!(!after["items"].as_array().unwrap().is_empty());
    }
}
