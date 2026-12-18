//! Exercise the public API against disposable profiles and synthetic files only.
use reqwest::{Client, StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(15);

struct Server {
    process: Child,
    client: Client,
    url: String,
    owner: String,
}

impl Server {
    async fn start(root: &Path) -> Self {
        let mut process = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .args(["serve", "--profile"])
            .arg(root.join("profile"))
            .args(["--port", "0", "--passphrase-stdin", "--print-token"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        process
            .stdin
            .take()
            .unwrap()
            .write_all(b"synthetic files test passphrase\n")
            .await
            .unwrap();
        let mut line = String::new();
        let output = process.stdout.take().unwrap();
        timeout(WAIT, BufReader::new(output).read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        let url = ready["url"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        assert_eq!(Url::parse(&url).unwrap().host_str(), Some("127.0.0.1"));
        Self {
            process,
            url,
            owner: ready["token"].as_str().unwrap().into(),
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(WAIT)
                .build()
                .unwrap(),
        }
    }
    async fn call(&self, token: &str, method: &str, p: Value, want: StatusCode) -> Value {
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(&p)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let data: Value = response.json().await.unwrap();
        assert_eq!(status, want, "{method} {:?}", data["error"]);
        data
    }
    async fn ok(&self, method: &str, p: Value) -> Value {
        self.call(&self.owner, method, p, StatusCode::OK).await
    }
    async fn register(&self, root: &Path, name: &str, trusted: bool) -> Value {
        self.ok(
            "project.register",
            json!({"requestId":name,"path":root.join(name),"trusted":trusted}),
        )
        .await["projectId"]
            .clone()
    }
    async fn issue(&self, project: &Value, scope: &str) -> String {
        self.ok(
            "client.issue",
            json!({"requestId":scope,"projectId":project,"scopes":[scope]}),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .into()
    }
}

#[tokio::test]
async fn stale_and_duplicate_saves_and_restart_safe_external_change_polling() {
    let root = tempdir().unwrap();
    let project = root.path().join("source");
    fs::create_dir(&project).unwrap();
    let file = project.join("hello.txt");
    fs::write(&file, "hello").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o750)).unwrap();
    let mut server = Server::start(root.path()).await;
    let id = server.register(root.path(), "source", true).await;
    let reader = server.issue(&id, "fileRead").await;
    let writer = server.issue(&id, "fileWrite").await;
    let target = json!({"projectId":id,"path":"hello.txt"});
    let first = server
        .call(&reader, "file.read", target.clone(), StatusCode::OK)
        .await;
    assert_eq!(first["text"], "hello");
    let mut poll = target.clone();
    poll["version"] = first["version"].clone();
    assert_eq!(
        server.ok("file.watch", poll.clone()).await["changed"],
        false
    );

    let mut save = poll.clone();
    save["text"] = json!("edited");
    save["requestId"] = json!("save");
    let receipt = server
        .call(&writer, "file.write", save.clone(), StatusCode::OK)
        .await;
    assert_eq!(fs::read_to_string(&file).unwrap(), "edited");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o750
    );
    let state = server.ok("file.watch", poll.clone()).await;
    assert_eq!(state["changed"], true);
    assert_eq!(state["version"], receipt["version"]);
    assert_ne!(state["version"], first["version"]);
    server.process.kill().await.unwrap();

    // Change bytes without changing length while the server is stopped.
    fs::write(&file, "newest").unwrap();
    let server = Server::start(root.path()).await;
    poll["version"] = receipt["version"].clone();
    let changed = server
        .call(&reader, "file.watch", poll.clone(), StatusCode::OK)
        .await;
    assert_eq!(changed["changed"], true);
    assert_eq!(changed["exists"], true);
    assert_eq!(
        changed["version"],
        server.ok("file.read", target.clone()).await["version"]
    );
    assert_eq!(
        server
            .call(&writer, "file.write", save.clone(), StatusCode::OK)
            .await,
        receipt
    );
    save["version"] = receipt["version"].clone();
    let conflict = server
        .call(&writer, "file.write", save.clone(), StatusCode::CONFLICT)
        .await;
    assert_eq!(conflict["error"]["code"], "request_conflict");
    save["requestId"] = json!("retry-stale");
    let conflict = server
        .call(&writer, "file.write", save, StatusCode::CONFLICT)
        .await;
    assert_eq!(conflict["error"]["code"], "file_changed");
    assert_eq!(fs::read_to_string(&file).unwrap(), "newest");
    assert_eq!(fs::read_dir(&project).unwrap().count(), 1);

    fs::remove_file(&file).unwrap();
    assert_eq!(
        server.ok("file.watch", poll).await,
        json!({"path":"hello.txt","version":null,"changed":true,"exists":false})
    );
    assert_eq!(
        server.ok("file.watch", target.clone()).await["changed"],
        false
    );
    fs::write(&file, "restored").unwrap();
    assert_eq!(server.ok("file.watch", target).await["changed"], true);
}

#[tokio::test]
async fn grants_are_independent_project_scoped_and_checkout_bound() {
    let root = tempdir().unwrap();
    let server = Server::start(root.path()).await;
    for name in ["mine", "other", "untrusted"] {
        let path = root.path().join(name);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("data"), name).unwrap();
    }
    let mine = server.register(root.path(), "mine", true).await;
    let other = server.register(root.path(), "other", true).await;
    let untrusted = server.register(root.path(), "untrusted", false).await;
    for scope in ["fileRead", "fileWrite"] {
        server
            .call(
                &server.owner,
                "client.issue",
                json!({"requestId":"no-global","scopes":["read",scope]}),
                StatusCode::BAD_REQUEST,
            )
            .await;
    }
    let reader = server.issue(&mine, "fileRead").await;
    let writer = server.issue(&mine, "fileWrite").await;
    let history = server.issue(&mine, "read").await;
    let target = json!({"projectId":mine,"path":"data"});
    for token in [&writer, &history] {
        server
            .call(token, "file.read", target.clone(), StatusCode::FORBIDDEN)
            .await;
    }
    let save =
        json!({"requestId":"no-save","projectId":mine,"path":"data","text":"stolen","version":"x"});
    server
        .call(&reader, "file.write", save, StatusCode::FORBIDDEN)
        .await;
    for method in [
        "file.read",
        "file.list",
        "file.watch",
        "file.search",
        "file.write",
    ] {
        let mut params = json!({"projectId":other});
        if method == "file.search" {
            params["query"] = json!("other");
        } else if method != "file.list" {
            params["path"] = json!("data");
        }
        let token = if method == "file.write" {
            params["requestId"] = json!("no-cross");
            params["version"] = json!("x");
            params["text"] = json!("ignored");
            &writer
        } else {
            &reader
        };
        server
            .call(token, method, params, StatusCode::FORBIDDEN)
            .await;
    }
    let denied = server
        .call(
            &server.owner,
            "file.read",
            json!({"projectId":untrusted,"path":"data"}),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(denied["error"]["code"], "untrusted");
    let thread = server
        .ok(
            "thread.start",
            json!({"requestId":"start","agent":"fake","projectId":mine,"prompt":"hello"}),
        )
        .await;
    let scoped = json!({"projectId":mine,"threadId":thread["threadId"],"path":"data"});
    assert_eq!(
        server
            .call(&reader, "file.read", scoped, StatusCode::OK)
            .await["text"],
        "mine"
    );
    // A replacement directory at a registered path is not the original checkout.
    fs::rename(root.path().join("mine"), root.path().join("old")).unwrap();
    fs::create_dir(root.path().join("mine")).unwrap();
    fs::write(root.path().join("mine/data"), "outsider").unwrap();
    server
        .call(&reader, "file.read", target, StatusCode::CONFLICT)
        .await;
}

#[tokio::test]
async fn relative_tree_and_literal_search_skip_unsafe_entries_and_bound_results() {
    let root = tempdir().unwrap();
    let project = root.path().join("source");
    let outside = root.path().join("sibling");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("outside"), "needle outside").unwrap();
    fs::create_dir_all(project.join("src")).unwrap();
    fs::create_dir_all(project.join("src/.git")).unwrap();
    fs::write(
        project.join("src/text.rs"),
        "first\n🦀 needle.+!\nneedle.+\n",
    )
    .unwrap();
    fs::write(project.join("src/binary"), [0, 1, b'n']).unwrap();
    fs::write(project.join("src/large"), vec![b'a'; 256 * 1024 + 1]).unwrap();
    fs::write(project.join("src/nonutf8"), [0xff]).unwrap();
    for hidden in [
        "src/.git/config",
        ".env.local",
        "id_rsa",
        "credentials.json",
        "signing.PEM",
        "session.json",
        "access_token.json",
        "local.keychain-db",
        "secrets",
    ] {
        fs::write(project.join(hidden), "needle hidden").unwrap();
    }
    symlink(&outside, project.join("dirlink")).unwrap();
    symlink(outside.join("outside"), project.join("filelink")).unwrap();
    fs::hard_link(outside.join("outside"), project.join("hard")).unwrap();
    assert!(
        Command::new("/usr/bin/mkfifo")
            .env_clear()
            .arg(project.join("pipe"))
            .status()
            .await
            .unwrap()
            .success()
    );

    let server = Server::start(root.path()).await;
    let id = server.register(root.path(), "source", true).await;
    let listing = server.ok("file.list", json!({"projectId":id})).await;
    assert_eq!(
        listing,
        json!({"entries":[{"path":"src","kind":"directory","size":null}],"truncated":false})
    );
    let sub = server
        .ok("file.list", json!({"projectId":id,"path":"src","limit":1}))
        .await;
    assert_eq!(sub["entries"].as_array().unwrap().len(), 1);
    assert_eq!(sub["entries"][0]["path"], "src/binary");
    assert_eq!(sub["truncated"], true);
    let found = server
        .ok("file.search", json!({"projectId":id,"query":"needle"}))
        .await;
    assert_eq!(found["matches"].as_array().unwrap().len(), 2);
    assert_eq!(
        found["matches"][0],
        json!({"path":"src/text.rs","line":2,"column":3,"preview":"🦀 needle.+!"})
    );
    assert_eq!(found["truncated"], true);
    let limited = server
        .ok(
            "file.search",
            json!({"projectId":id,"path":"src","query":"needle.+","limit":1}),
        )
        .await;
    assert_eq!(limited["matches"].as_array().unwrap().len(), 1);
    assert_eq!(limited["truncated"], true);
    let none = server
        .ok("file.search", json!({"projectId":id,"query":"needle.*"}))
        .await;
    assert_eq!(none["matches"], json!([]));

    for path in [
        "",
        "/abs",
        ".",
        "./data",
        "..",
        "src/../data",
        "src//text.rs",
        "src/text.rs/",
        "src\\text.rs",
        "C:data",
        "src/\0",
        "src/.git/config",
        "src/.GiT/config",
        ".env.local",
        "id_rsa",
        "credentials.json",
        "signing.PEM",
        "session.json",
        "access_token.json",
        "local.keychain-db",
        "src/binary",
        "src/nonutf8",
        "src/large",
    ] {
        server
            .call(
                &server.owner,
                "file.read",
                json!({"projectId":id,"path":path}),
                StatusCode::BAD_REQUEST,
            )
            .await;
    }
    for path in ["dirlink/outside", "filelink", "hard", "pipe"] {
        let params = json!({"projectId":id,"path":path});
        server
            .call(
                &server.owner,
                "file.read",
                params.clone(),
                StatusCode::FORBIDDEN,
            )
            .await;
        server
            .call(&server.owner, "file.watch", params, StatusCode::FORBIDDEN)
            .await;
        server.call(&server.owner,"file.write",json!({"requestId":"refused","projectId":id,"path":path,"version":"x","text":"unsafe"}),StatusCode::FORBIDDEN).await;
    }
    for query in ["".into(), "x\ny".into(), "z".repeat(257)] {
        server
            .call(
                &server.owner,
                "file.search",
                json!({"projectId":id,"query":query}),
                StatusCode::BAD_REQUEST,
            )
            .await;
    }
    for invalid in [0, 101] {
        server
            .call(
                &server.owner,
                "file.search",
                json!({"projectId":id,"query":"x","limit":invalid}),
                StatusCode::BAD_REQUEST,
            )
            .await;
    }
    assert_eq!(
        fs::read_to_string(outside.join("outside")).unwrap(),
        "needle outside"
    );
}

#[tokio::test]
async fn elevated_clients_do_not_follow_replacement_folders() {
    let root = tempdir().unwrap();
    let server = Server::start(root.path()).await;
    let path = root.path().join("app");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("notes"), "original").unwrap();
    let project = server.register(root.path(), "app", true).await;
    let key = server.issue(&project, "fileRead").await;
    let history = server.issue(&project, "read").await;
    let read = json!({"projectId":project,"path":"notes"});
    let bind = |req: &str| json!({"requestId":req,"projectId":project,"path":path,"trusted":true});
    server.ok("project.bind", bind("same")).await;
    assert_eq!(
        server
            .call(&key, "file.read", read.clone(), StatusCode::OK)
            .await["text"],
        "original"
    );
    fs::rename(&path, root.path().join("old")).unwrap();
    fs::create_dir(&path).unwrap();
    fs::write(path.join("notes"), "replacement").unwrap();
    server.ok("project.bind", bind("new")).await;
    server
        .call(&key, "file.read", read.clone(), StatusCode::UNAUTHORIZED)
        .await;
    assert_eq!(server.ok("file.read", read).await["text"], "replacement");
    server
        .call(&history, "project.list", json!({}), StatusCode::OK)
        .await;
}

#[tokio::test]
async fn an_active_nested_checkout_blocks_overlapping_saves() {
    let root = tempdir().unwrap();
    let server = Server::start(root.path()).await;
    let inner = root.path().join("outer/inner");
    fs::create_dir_all(&inner).unwrap();
    fs::write(inner.join("shared"), "original").unwrap();
    let project = server.register(root.path(), "outer", true).await;
    let nested = server.register(root.path(), "outer/inner", true).await;
    let read = json!({"projectId":project,"path":"inner/shared"});
    let version = server.ok("file.read", read).await["version"].clone();
    server
        .ok(
            "thread.start",
            json!({"requestId":"run","projectId":nested,"agent":"fake","prompt":"wait"}),
        )
        .await;
    let save = json!({"requestId":"save","projectId":project,"path":"inner/shared","version":version,"text":"changed"});
    assert_eq!(
        server
            .call(&server.owner, "file.write", save, StatusCode::CONFLICT)
            .await["error"]["code"],
        "busy"
    );
    assert_eq!(
        fs::read_to_string(inner.join("shared")).unwrap(),
        "original"
    );
}
