//! Synthetic native files, isolated HOME, disposable profiles and loopback only.
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tempfile::{TempDir, tempdir};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const ID: &str = "00000000-1111-4222-8333-444444444444";
const LIMIT: Duration = Duration::from_secs(25);

struct Server {
    child: Child,
    http: Client,
    url: String,
    token: String,
}

impl Server {
    async fn start(root: &Path, name: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .env("HOME", root)
            .args(["serve", "--profile"])
            .arg(root.join(name))
            .args(["--passphrase-stdin", "--print-token"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"synthetic import fixture\n")
            .await
            .unwrap();
        let mut line = String::new();
        timeout(
            LIMIT,
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line),
        )
        .await
        .unwrap()
        .unwrap();
        let start: Value = serde_json::from_str(&line).unwrap();
        let url = start["url"].as_str().unwrap().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        Self {
            child,
            http: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            url,
            token: start["token"].as_str().unwrap().to_owned(),
        }
    }
    async fn post(&self, token: &str, method: &str, args: &Value) -> (StatusCode, Value) {
        let res = self
            .http
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(args)
            .send()
            .await
            .unwrap();
        (res.status(), res.json().await.unwrap())
    }
    async fn ok(&self, method: &str, args: Value) -> Value {
        let (s, v) = self.post(&self.token, method, &args).await;
        assert_eq!(
            s,
            StatusCode::OK,
            "{method} failed with {:?}",
            v["error"]["code"]
        );
        v
    }
    async fn fails(&self, method: &str, args: Value, code: &str) {
        let (s, v) = self.post(&self.token, method, &args).await;
        assert!(s.is_client_error(), "{method} unexpectedly returned {s}");
        assert_eq!(v["error"]["code"], code);
    }
}

struct Demo {
    _tmp: TempDir,
    home: PathBuf,
    project: PathBuf,
    server: Server,
    id: Value,
}

impl Demo {
    async fn new() -> Self {
        let tmp = tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let project = home.join("work");
        for p in [
            &project,
            &home.join(".codex/sessions"),
            &home.join(".claude/projects/demo"),
        ] {
            fs::create_dir_all(p).unwrap();
        }
        let server = Server::start(&home, "first").await;
        let id = server
            .ok(
                "project.register",
                json!({"requestId":"create","path":project,"trusted":true}),
            )
            .await["projectId"]
            .clone();
        Self {
            _tmp: tmp,
            home,
            project,
            server,
            id,
        }
    }
    fn args(&self) -> Value {
        json!({"projectId":self.id,"source":"codex","path":"one.jsonl"})
    }
    fn metadata(&self) -> Value {
        json!({"type":"session_meta","payload":{"id":ID,"cwd":self.project,"base_instructions":"hidden instructions","creator_account_id":"hidden-user"}})
    }
    fn file(&self) -> PathBuf {
        self.home.join(".codex/sessions/one.jsonl")
    }
    fn write(&self, rows: &[Value]) {
        write(&self.file(), rows)
    }
    fn standard(&self) -> Vec<Value> {
        vec![
            self.metadata(),
            json!({"type":"response_item","payload":{"role":"user","content":[{"type":"input_text","text":"hidden system text"}]}}),
            legacy("user_message", "Write a small test"),
            json!({"type":"event_msg","payload":{"type":"agent_reasoning","text":"hidden reasoning"}}),
            legacy("agent_message", "Done."),
            legacy("user_message", "hidden rolled back"),
            legacy("agent_message", "hidden answer"),
            json!({"type":"event_msg","payload":{"type":"thread_rolled_back","num_turns":1}}),
            legacy("user_message", "Show me the result"),
            legacy("agent_message", "Authorization: Bearer hidden"),
            legacy("agent_message", "It passed."),
        ]
    }
}

fn write(path: &Path, rows: &[Value]) {
    let lines = rows
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(path, lines).unwrap();
    // A user's default umask may permit group writes on Linux.
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn legacy(kind: &str, text: &str) -> Value {
    json!({"type":"event_msg","payload":{"type":kind,"message":text}})
}

fn confirm(mut args: Value, preview: &Value, request: &str) -> Value {
    args["previewDigest"] = preview["origin"]["previewDigest"].clone();
    args["confirmShared"] = json!(true);
    args["requestId"] = json!(request);
    args
}

fn safe(body: &Value, home: &Path) {
    let raw = body.to_string();
    assert!(!raw.contains("hidden") && !raw.contains(ID) && !raw.contains(home.to_str().unwrap()));
}

#[tokio::test]
async fn confirm_exact_reviewed_history_once_and_sync_without_native_handles() {
    let mut demo = Demo::new().await;
    let s = &demo.server;
    let rows = demo.standard();
    demo.write(&rows);
    let preview = s.ok("session.preview", demo.args()).await;
    assert_eq!(preview["origin"]["historyOnly"], true);
    assert_eq!(preview["redactedMessages"], 1);
    let visible = json!([
        {"role":"user","text":"Write a small test"},
        {"role":"assistant","text":"Done."},
        {"role":"user","text":"Show me the result"},
        {"role":"assistant","text":"[Sensitive message omitted]"},
        {"role":"assistant","text":"It passed."}
    ]);
    assert_eq!(preview["messages"], visible);
    safe(&preview, &demo.home);
    assert_eq!(s.ok("thread.list", json!({})).await["threads"], json!([]));
    let request = confirm(demo.args(), &preview, "accept");
    let mut refused = request.clone();
    refused["confirmShared"] = json!(false);
    s.fails("session.import", refused, "invalid_params").await;
    let mut changed = rows.clone();
    changed.push(legacy("agent_message", "This was not reviewed."));
    demo.write(&changed);
    s.fails("session.import", request.clone(), "stale_preview")
        .await;
    assert_eq!(s.ok("thread.list", json!({})).await["threads"], json!([]));
    demo.write(&rows);
    let (a, b) = tokio::join!(
        s.ok("session.import", request.clone()),
        s.ok("session.import", request.clone())
    );
    assert_eq!(a, b);
    assert_eq!(a["existing"], false);
    assert_eq!(a["origin"], preview["origin"]);
    let dup = s
        .ok("session.import", confirm(demo.args(), &preview, "again"))
        .await;
    assert_eq!(a["threadId"], dup["threadId"]);
    assert_eq!(dup["existing"], true);
    demo.write(&changed);
    let revised = s.ok("session.preview", demo.args()).await;
    s.fails(
        "session.import",
        confirm(demo.args(), &revised, "revised"),
        "session_changed",
    )
    .await;
    let query = json!({"threadId":a["threadId"]});
    let snapshot = s.ok("thread.read", query.clone()).await;
    safe(&snapshot, &demo.home);
    assert_eq!(snapshot["thread"]["imported"], preview["origin"]);
    assert_eq!(snapshot["thread"]["path"], Value::Null);
    assert_eq!(snapshot["thread"]["accountId"], Value::Null);
    assert_eq!(snapshot["turns"].as_array().unwrap().len(), 2);
    let items: Vec<_> = snapshot["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| json!({"role":i["role"],"text":i["text"]}))
        .collect();
    assert_eq!(json!(items), visible);
    let start = json!({"threadId":a["threadId"],"requestId":"go","prompt":"never run"});
    s.fails("turn.start", start.clone(), "history_only").await;
    for command in ["thread.fork", "thread.rewind", "turn.retry"] {
        s.fails(command,json!({"requestId":command,"threadId":a["threadId"],"turnId":snapshot["thread"]["turnId"]}),"history_only").await;
    }
    let other = Server::start(&demo.home, "other").await;
    let code = s.ok("device.invite", json!({"requestId":"invite"})).await["code"].clone();
    other
        .ok("device.join", json!({"code":code,"requestId":"join"}))
        .await;
    let remote = timeout(LIMIT, async {
        loop {
            let (status, remote) = other.post(&other.token, "thread.read", &query).await;
            if status == StatusCode::OK {
                break remote;
            }
            assert_eq!(status, StatusCode::NOT_FOUND);
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(remote["items"], snapshot["items"]);
    assert_eq!(remote["thread"], snapshot["thread"]);
    other.fails("turn.start", start, "history_only").await;
    fs::remove_file(demo.file()).unwrap();
    demo.server.child.kill().await.unwrap();
    let reopened = Server::start(&demo.home, "first").await;
    assert_eq!(reopened.ok("session.import", request).await, a);
    assert_eq!(
        reopened.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn paginated_codex_uses_completed_messages_only() {
    let d = Demo::new().await;
    let mut meta = d.metadata();
    meta["payload"]["history_mode"] = json!("paginated");
    let event = |kind: &str, content: Value| {
        json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":ID,
        "item":{"type":kind,"content":content}}})
    };
    d.write(&[
        meta,
        legacy("user_message", "hidden legacy echo"),
        event(
            "UserMessage",
            json!([{"type":"text","text":"Hi"},{"type":"image","url":"hidden"}]),
        ),
        event("Reasoning", json!([{"type":"Text","text":"hidden"}])),
        event("AgentMessage", json!([{"type":"Text","text":"Hello"}])),
    ]);
    let p = d.server.ok("session.preview", d.args()).await;
    assert_eq!(
        p["messages"],
        json!([{"role":"user","text":"Hi"},{"role":"assistant","text":"Hello"}])
    );
    safe(&p, &d.home);
}

#[tokio::test]
async fn claude_import_follows_main_chain_without_sidechains_tools_or_summaries() {
    let d = Demo::new().await;
    let path = d.home.join(".claude/projects/demo/session.jsonl");
    let args = json!({"projectId":d.id,"source":"claude","path":path});
    let id = |n: u8| format!("00000000-1111-4222-8333-4444444444{n:02}");
    let row = |i: u8, parent: Option<u8>, role: &str, content: Value| {
        json!({
            "type":role,"uuid":id(i),"parentUuid":parent.map(id),
            "cwd":d.project,"sessionId":ID,"message":{"role":role,"content":content}
        })
    };
    let mut metadata = row(5, Some(4), "user", json!("hidden metadata"));
    metadata["isMeta"] = json!(true);
    let mut side = row(7, Some(6), "assistant", json!("hidden side agent"));
    side["isSidechain"] = json!(true);
    let mut rows = vec![
        row(1, None, "user", json!("Status?")),
        row(2, Some(1), "assistant", json!("hidden abandoned answer")),
        row(
            3,
            Some(1),
            "assistant",
            json!([{"type":"tool_use","input":"hidden"}]),
        ),
        row(
            4,
            Some(3),
            "user",
            json!([{"type":"tool_result","content":"hidden"}]),
        ),
        metadata,
        row(
            6,
            Some(5),
            "assistant",
            json!([{"type":"thinking","thinking":"hidden"},{"type":"text","text":"Ready"}]),
        ),
        side,
    ];
    write(&path, &rows);
    let p = d.server.ok("session.preview", args.clone()).await;
    safe(&p, &d.home);
    assert_eq!(
        p["messages"],
        json!([{"role":"user","text":"Status?"},{"role":"assistant","text":"Ready"}])
    );
    let imported = d
        .server
        .ok("session.import", confirm(args.clone(), &p, "save"))
        .await;
    let result = d
        .server
        .ok("thread.read", json!({"threadId":imported["threadId"]}))
        .await;
    safe(&result, &d.home);
    assert_eq!(result["thread"]["imported"]["source"], "claude");
    rows[5]["parentUuid"] = json!(id(6));
    write(&path, &rows);
    d.server
        .fails("session.preview", args.clone(), "invalid_params")
        .await;
    rows[5]["parentUuid"] = json!(id(5));
    rows[5]["sessionId"] = json!(id(42));
    write(&path, &rows);
    d.server
        .fails("session.preview", args, "invalid_params")
        .await;
}

#[tokio::test]
async fn only_the_owner_can_choose_a_file_in_the_matching_trusted_project() {
    let d = Demo::new().await;
    let s = &d.server;
    d.write(&d.standard());
    let preview = s.ok("session.preview", d.args()).await;
    let grant = s
        .ok(
            "client.issue",
            json!({"requestId":"client","projectId":d.id,"scopes":["read","run","approve"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let import = confirm(d.args(), &preview, "auth");
    for (method, args) in [
        ("session.preview", d.args()),
        ("session.import", import.clone()),
    ] {
        assert_eq!(s.post(token, method, &args).await.0, StatusCode::FORBIDDEN);
    }
    let mut meta = d.metadata();
    meta["payload"]["cwd"] = json!(d.home);
    d.write(&[meta, legacy("user_message", "No")]);
    s.fails("session.preview", d.args(), "project_mismatch")
        .await;
    d.write(&d.standard());
    s.ok(
        "project.bind",
        json!({"requestId":"untrust","path":d.project,"projectId":d.id,"trusted":false}),
    )
    .await;
    s.fails("session.preview", d.args(), "untrusted").await;
    s.fails("session.import", import, "untrusted").await;
    assert_eq!(s.ok("thread.list", json!({})).await["threads"], json!([]));
}

#[tokio::test]
async fn path_boundaries_malformed_rows_and_known_secrets_fail_closed() {
    let d = Demo::new().await;
    let s = &d.server;
    let root = d.home.join(".codex/sessions");
    d.write(&d.standard());
    let alternate = d.home.join("outside.jsonl");
    fs::copy(d.file(), &alternate).unwrap();
    symlink(&alternate, root.join("link.jsonl")).unwrap();
    symlink(&d.home, root.join("escape")).unwrap();
    fs::hard_link(d.file(), root.join("alias.jsonl")).unwrap();
    for path in [
        "link.jsonl",
        "escape/outside.jsonl",
        "alias.jsonl",
        "../../outside.jsonl",
        "one.jsonl",
        "x.log",
        alternate.to_str().unwrap(),
    ] {
        let mut args = d.args();
        args["path"] = json!(path);
        s.fails("session.preview", args, "invalid_params").await;
    }
    fs::remove_file(root.join("alias.jsonl")).unwrap();
    fs::set_permissions(d.file(), fs::Permissions::from_mode(0o660)).unwrap();
    s.fails("session.preview", d.args(), "invalid_params").await;
    fs::set_permissions(d.file(), fs::Permissions::from_mode(0o600)).unwrap();
    s.ok("session.preview", d.args()).await;
    for rows in [
        vec![d.metadata()],
        vec![d.metadata(), legacy("agent_message", "orphan")],
        vec![
            d.metadata(),
            d.metadata(),
            legacy("user_message", "duplicate"),
        ],
        vec![
            d.metadata(),
            json!({"type":"event_msg","payload":{"type":"user_message"}}),
        ],
        vec![
            d.metadata(),
            legacy("user_message", "x"),
            json!({"type":"event_msg","payload":{"type":"thread_rolled_back","num_turns":2}}),
        ],
        vec![
            d.metadata(),
            legacy("user_message", &"a".repeat(512 * 1024 + 1)),
        ],
    ] {
        d.write(&rows);
        s.fails("session.preview", d.args(), "invalid_params").await;
    }
    fs::write(d.file(), b"{invalid json").unwrap();
    s.fails("session.preview", d.args(), "invalid_params").await;
    fs::File::create(d.file())
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    s.fails("session.preview", d.args(), "invalid_params").await;
    d.write(&[
        d.metadata(),
        legacy("user_message", "never-a-"),
        legacy("agent_message", "real-credential"),
    ]);
    let preview = s.ok("session.preview", d.args()).await;
    s.ok("account.save",json!({"requestId":"profile","name":"Example","agent":"codex","credential":"never-a-real-credential"})).await;
    s.fails("session.preview", d.args(), "invalid_params").await;
    s.fails(
        "session.import",
        confirm(d.args(), &preview, "blocked"),
        "invalid_params",
    )
    .await;
    assert_eq!(s.ok("thread.list", json!({})).await["threads"], json!([]));
}

#[tokio::test]
async fn full_history_precedes_thread_visibility_across_replication_pages() {
    let d = Demo::new().await;
    let s = &d.server;
    let mut rows = vec![d.metadata()];
    // More than one replication batch (256 rows) and one thread.read page.
    for n in 1..=110 {
        rows.push(legacy("user_message", &format!("Prompt {n}")));
        rows.push(legacy("agent_message", &format!("Answer {n}")));
    }
    d.write(&rows);
    let preview = s.ok("session.preview", d.args()).await;
    let receipt = s
        .ok("session.import", confirm(d.args(), &preview, "save"))
        .await;
    let peer = Server::start(&d.home, "second").await;
    let code = s.ok("device.invite", json!({"requestId":"invite"})).await["code"].clone();
    peer.ok("device.join", json!({"requestId":"join","code":code}))
        .await;
    let query = json!({"threadId":receipt["threadId"],"limit":100});
    let recent = timeout(LIMIT, async {
        loop {
            let (status, body) = peer.post(&peer.token, "thread.read", &query).await;
            if status.is_success() {
                break body;
            }
            assert_eq!(status, StatusCode::NOT_FOUND);
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(recent["items"].as_array().unwrap().len(), 200);
    assert_eq!(recent["items"][199]["text"], "Answer 110");
    let first = peer
        .ok(
            "thread.read",
            json!({"threadId":receipt["threadId"],"before":recent["before"]}),
        )
        .await;
    assert_eq!(first["items"].as_array().unwrap().len(), 20);
    assert_eq!(first["items"][0]["text"], "Prompt 1");
    peer.ok(
        "project.bind",
        json!({"requestId":"bind","projectId":d.id,"path":d.project,"trusted":true}),
    )
    .await;
    let again = peer
        .ok("session.import", confirm(d.args(), &preview, "dedup"))
        .await;
    assert_eq!(again["threadId"], receipt["threadId"]);
    assert_eq!(again["existing"], true);
}

#[tokio::test]
async fn owner_sees_only_the_text_that_will_be_shared() {
    let d = Demo::new().await;
    let mut input = vec![d.metadata(), legacy("user_message", "Status update")];
    for text in [
        "hidden password value",
        "api_key=hidden",
        "https://hidden:secret@example.invalid",
        "<system-reminder>hidden",
        "hidden\u{202e}",
    ] {
        input.push(legacy("agent_message", text));
    }
    input.push(legacy("user_message", ""));
    input.push(legacy("agent_message", "Image details omitted"));
    d.write(&input);
    let p = d.server.ok("session.preview", d.args()).await;
    safe(&p, &d.home);
    assert_eq!(p["messages"][6]["text"], "[Non-text input omitted]");
    assert_eq!(p["redactedMessages"], 5);
    let import = d
        .server
        .ok("session.import", confirm(d.args(), &p, "save"))
        .await;
    let snapshot = d
        .server
        .ok("thread.read", json!({"threadId":import["threadId"]}))
        .await;
    safe(&snapshot, &d.home);
    assert_eq!(snapshot["turns"].as_array().unwrap().len(), 2);
    let items = snapshot["items"].as_array().unwrap();
    for (message, item) in p["messages"].as_array().unwrap().iter().zip(items) {
        assert_eq!(message["text"], item["text"]);
    }
}
