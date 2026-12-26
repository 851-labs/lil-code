//! Black-box tests. Use only the executable and its documented wire format.
#[path = "http/sidebar.rs"]
mod sidebar;

use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Stdio, time::Duration};

use reqwest::{Client, Response, StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const BINARY: &str = env!("CARGO_BIN_EXE_miso");
const PASSPHRASE: &str = "isolated integration profile secret";
const LIMIT: Duration = Duration::from_secs(15);

fn binary() -> Command {
    let mut cmd = Command::new(BINARY);
    cmd.env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    cmd
}

async fn feed(child: &mut Child, input: &str) {
    let mut pipe = child.stdin.take().unwrap();
    pipe.write_all(input.as_bytes()).await.unwrap();
    pipe.write_all(b"\n").await.unwrap();
}

async fn launch(profile: &Path, passphrase: &str) -> Child {
    let mut child = binary()
        .args(["serve", "--profile"])
        .arg(profile)
        .args(["--port", "0", "--passphrase-stdin", "--print-token"])
        .spawn()
        .unwrap();
    feed(&mut child, passphrase).await;
    child
}

async fn expect_rejected(profile: &Path, passphrase: &str) {
    let child = launch(profile, passphrase).await;
    let failed = timeout(LIMIT, child.wait_with_output())
        .await
        .expect("second instance or invalid passphrase must fail promptly")
        .unwrap();
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&failed.stderr).contains(passphrase));
}

struct Server {
    process: Child,
    client: Client,
    base: String,
    token: String,
}

impl Server {
    async fn start(profile: &Path) -> Self {
        let mut child = launch(profile, PASSPHRASE).await;
        let mut line = String::new();
        let mut stdout = BufReader::new(child.stdout.as_mut().unwrap());
        timeout(LIMIT, stdout.read_line(&mut line))
            .await
            .expect("timed out waiting for server address")
            .unwrap();
        if line.is_empty() {
            let stopped = timeout(LIMIT, child.wait_with_output())
                .await
                .unwrap()
                .unwrap();
            panic!(
                "server exited at startup: {}",
                String::from_utf8_lossy(&stopped.stderr)
            );
        }
        let ready: Value = serde_json::from_str(&line).unwrap();
        let base = ready["url"]
            .as_str()
            .unwrap()
            .trim_end_matches('/')
            .to_owned();
        assert_eq!(Url::parse(&base).unwrap().host_str(), Some("127.0.0.1"));
        let token = ready["token"].as_str().unwrap().to_owned();
        assert!(token.len() >= 32);
        let client = Client::builder()
            .no_proxy()
            .connect_timeout(LIMIT)
            .timeout(LIMIT)
            .redirect(Policy::none())
            .build()
            .unwrap();
        Self {
            process: child,
            client,
            base,
            token,
        }
    }

    fn route(&self, method: &str) -> String {
        format!("{}/v1/{method}", self.base)
    }

    async fn post(&self, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(self.route(method))
            .bearer_auth(token)
            .json(&params)
            .send()
            .await
            .unwrap();
        let status = response.status();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body: Value = response.json().await.unwrap();
        if !status.is_success() {
            assert!(body["error"]["code"].is_string());
            assert!(body["error"]["message"].is_string());
        }
        (status, body)
    }

    async fn request(
        &self,
        token: &str,
        method: &str,
        params: Value,
        expected: StatusCode,
    ) -> Value {
        let (status, body) = self.post(token, method, params).await;
        assert_eq!(
            status, expected,
            "{method} error {:?}",
            body["error"]["code"]
        );
        body
    }

    async fn ok(&self, method: &str, params: Value) -> Value {
        self.request(&self.token, method, params, StatusCode::OK)
            .await
    }

    async fn example(&self, method: &str) -> Value {
        let mut description = self.ok("api.describe", json!({"method":method})).await;
        assert!(description["example"].is_object());
        description["example"].take()
    }

    async fn cli(&self, args: &[&str], stdin: Option<&str>) -> Value {
        self.cli_as(&self.token, args, stdin).await
    }

    async fn cli_as(&self, token: &str, args: &[&str], stdin: Option<&str>) -> Value {
        let mut client = binary()
            .env("MISO_URL", &self.base)
            .env("MISO_TOKEN", token)
            .arg("api")
            .args(args)
            .spawn()
            .unwrap();
        if let Some(input) = stdin {
            feed(&mut client, input).await;
        }
        let output = timeout(LIMIT, client.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert!(
            output.status.success(),
            "CLI failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }
}

#[tokio::test]
async fn private_arguments_are_rejected_before_connecting() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    for (method, field) in [
        ("account.save", "credential"),
        ("device.join", "code"),
        ("terminal.input", "dataBase64"),
    ] {
        let marker = "synthetic-private-argument";
        let payload = json!({(field): marker}).to_string();
        let output = timeout(
            LIMIT,
            binary()
                .env("MISO_URL", &url)
                .env("MISO_TOKEN", "test-client")
                .args(["api", "call", method, &payload])
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!output.status.success(), "{method}");
        assert!(output.stdout.is_empty());
        let message = String::from_utf8(output.stderr).unwrap();
        assert!(message.contains("stdin"));
        assert!(!message.contains(marker));
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
}

#[tokio::test]
async fn cli_and_http_agree_across_a_crash_and_retries() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join("profile");
    let folder = temp.path().join("sample");
    fs::create_dir(&folder).unwrap();
    let mut server = Server::start(&profile).await;
    expect_rejected(&profile, PASSPHRASE).await;

    let hello = server.ok("server.hello", json!({})).await;
    assert_eq!(hello["version"], 1);
    assert!(hello["deviceId"].is_string());
    let list = server.ok("api.list", json!({})).await;
    assert_eq!(list, server.cli(&["list", "--json"], None).await);
    assert!(
        list["methods"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["name"] == "project.register")
    );
    let describe = server
        .ok("api.describe", json!({"method":"project.register"}))
        .await;
    assert_eq!(
        describe,
        server
            .cli(&["describe", "project.register", "--json"], None)
            .await
    );
    assert!(describe["inputSchema"]["properties"]["requestId"].is_object());
    assert!(describe["resultSchema"]["properties"]["projectId"].is_object());
    let follow = server.cli(&["describe", "turn.start"], None).await;
    assert_eq!(follow["method"]["grant"], "run");
    assert_eq!(follow["example"]["threadId"], "t1");
    assert_eq!(
        follow,
        server
            .ok("api.describe", json!({"method":"turn.start"}))
            .await
    );
    let export = std::process::Command::new(env!("CARGO_BIN_EXE_miso"))
        .env_clear()
        .args(["api", "export"])
        .output()
        .unwrap();
    assert!(export.status.success());
    let reference: Value = serde_json::from_slice(&export.stdout).unwrap();
    assert_eq!(reference["version"], hello["version"]);
    assert_eq!(reference["methods"], list["methods"]);
    let methods = list["methods"].as_array().unwrap();
    let descriptions = reference["descriptions"].as_array().unwrap();
    assert_eq!(methods.len(), descriptions.len());
    for (entry, description) in methods.iter().zip(descriptions) {
        let info = server
            .ok("api.describe", json!({"method":entry["name"]}))
            .await;
        assert_eq!(&info, description);
        assert_eq!(info["method"], *entry);
        assert_eq!(info["inputSchema"]["type"], "object");
        assert_eq!(info["resultSchema"]["type"], "object");
        assert!(!info["example"].to_string().contains(&server.token));
    }

    let name = "encrypted-project-marker-76882";
    let params = json!({"requestId":"first","path":folder,"name":name});
    let receipt = server
        .cli(
            &["call", "project.register", "-"],
            Some(&params.to_string()),
        )
        .await;
    assert!(receipt["projectId"].is_string());
    assert_eq!(receipt, server.ok("project.register", params.clone()).await);
    let original = server.cli(&["call", "project.list", "{}"], None).await;
    let projects = original["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["projectId"], receipt["projectId"]);
    assert_eq!(projects[0]["trusted"], false);
    assert_eq!(projects[0]["name"], name);

    // A nonfunctional marker exercises the portable credential path with
    // no provider executable configured, no login and no provider request.
    let marker = "test-only-credential-220478";
    let save =
        json!({"requestId":"account","name":"Demo account","agent":"fake","credential":marker});
    let account = server
        .cli(&["call", "account.save", "-"], Some(&save.to_string()))
        .await;
    assert_eq!(account["credentialStatus"], "apiKey");
    assert!(!account.to_string().contains(marker));
    let issue = json!({"requestId":"grant","scopes":["read"]});
    let (grant, retry) = tokio::join!(
        server.ok("client.issue", issue.clone()),
        server.ok("client.issue", issue)
    );
    assert!(
        grant == retry,
        "concurrent retries must issue exactly one token"
    );
    let reader = grant["token"].as_str().unwrap();
    // Simulate sudden termination, with no deliberate checkpoint or shutdown.
    server.process.kill().await.unwrap();
    expect_rejected(&profile, "incorrect passphrase").await;
    assert_eq!(
        fs::metadata(&profile).unwrap().permissions().mode() & 0o077,
        0
    );
    let db = fs::read(profile.join("state.sqlite")).unwrap();
    assert!(!db.is_empty());
    assert!(!db.starts_with(b"SQLite format 3"));
    for entry in fs::read_dir(&profile).unwrap() {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_file() {
            continue;
        }
        assert_eq!(entry.metadata().unwrap().permissions().mode() & 0o077, 0);
        let bytes = fs::read(entry.path()).unwrap();
        for marker in [PASSPHRASE, name, marker, reader, &server.token] {
            assert!(
                !bytes.windows(marker.len()).any(|w| w == marker.as_bytes()),
                "plaintext in profile"
            );
        }
    }
    let mut next = Server::start(&profile).await;
    assert_eq!(
        next.ok("server.hello", json!({})).await["deviceId"],
        hello["deviceId"]
    );
    next.request(
        &server.token,
        "project.list",
        json!({}),
        StatusCode::UNAUTHORIZED,
    )
    .await;
    assert_eq!(
        original,
        next.request(reader, "project.list", json!({}), StatusCode::OK)
            .await
    );
    let accounts = next
        .request(reader, "account.list", json!({}), StatusCode::OK)
        .await;
    assert!(!accounts.to_string().contains(marker));
    assert_eq!(accounts["accounts"], json!([account]));
    assert_eq!(receipt, next.ok("project.register", params.clone()).await);
    let mut different = params;
    different["trusted"] = json!(true);
    let conflict = next
        .request(
            &next.token,
            "project.register",
            different,
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(conflict["error"]["code"], "request_conflict");
    assert_eq!(original, next.ok("project.list", json!({})).await);
    next.process.kill().await.unwrap();
}

#[tokio::test]
async fn one_read_only_workspace_can_precede_accounts_and_projects() {
    let temp = tempdir().unwrap();
    let mut server = Server::start(&temp.path().join("profile")).await;
    let grant = server
        .ok(
            "client.issue",
            json!({"requestId":"browse","scopes":["read"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let browse = |method| server.request(token, method, json!({}), StatusCode::OK);
    let current = browse("client.current").await;
    assert_eq!(
        current,
        json!({"clientId":grant["clientId"],"scopes":["read"],"accountId":null,"projectId":null})
    );
    for (method, collection) in [
        ("account.list", "accounts"),
        ("project.list", "projects"),
        ("thread.list", "threads"),
    ] {
        assert_eq!(browse(method).await[collection], json!([]));
    }
    let tools = browse("agent.list").await;
    for name in ["codex", "claude", "opencode"] {
        let agent = tools["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["agent"] == name)
            .unwrap();
        assert_eq!(
            agent,
            &json!({"agent":name,"available":false,"requiresAccount":true})
        );
    }
    let folder = temp.path().join("new");
    fs::create_dir(&folder).unwrap();
    let register = json!({"requestId":"register","path":folder,"trusted":false});
    server
        .request(
            token,
            "project.register",
            register.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
    let project = server.ok("project.register", register).await;
    assert_eq!(
        browse("project.list").await["projects"][0]["projectId"],
        project["projectId"]
    );
    assert_eq!(browse("account.list").await["accounts"], json!([]));
    let account = server
        .ok(
            "account.save",
            json!({
                "requestId":"create","agent":"codex","auth":"subscription","name":"Work"
            }),
        )
        .await;
    assert_eq!(browse("account.list").await["accounts"], json!([account]));
    for (method, params) in [
        (
            "client.issue",
            json!({"requestId":"elevate","scopes":["run"]}),
        ),
        (
            "account.bind",
            json!({"requestId":"bind","accountId":account["accountId"],"connected":true}),
        ),
        (
            "agent.inspect",
            json!({"agent":"codex","accountId":account["accountId"]}),
        ),
        (
            "thread.start",
            json!({"requestId":"send","accountId":account["accountId"],"prompt":"hello"}),
        ),
    ] {
        server
            .request(token, method, params, StatusCode::FORBIDDEN)
            .await;
    }
    assert_eq!(browse("thread.list").await["threads"], json!([]));
    assert_eq!(
        browse("account.list").await["accounts"][0]["credentialStatus"],
        "reauthenticationRequired"
    );
    server.process.kill().await.unwrap();
}

#[tokio::test]
async fn reject_unauthorized_and_invalid_commands() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join("profile");
    let mut server = Server::start(&profile).await;
    for req in [
        server.client.get(server.route("events")),
        server
            .client
            .post(server.route("api.list"))
            .json(&json!({})),
    ] {
        assert_eq!(req.send().await.unwrap().status(), StatusCode::UNAUTHORIZED);
    }
    let denied = server
        .request(
            "bad-token",
            "server.hello",
            json!({}),
            StatusCode::UNAUTHORIZED,
        )
        .await;
    assert_eq!(denied["error"]["code"], "unauthorized");
    let browser = server
        .client
        .post(server.route("api.list"))
        .bearer_auth(&server.token)
        .header("origin", "https://example.invalid")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(browser.status(), StatusCode::FORBIDDEN);
    assert!(
        !browser
            .headers()
            .contains_key("access-control-allow-origin")
    );

    let valid = temp.path().join("sample");
    fs::create_dir(&valid).unwrap();
    for args in [
        json!({"requestId":"bad1","path":profile}),
        json!({"requestId":"bad2","path":"relative"}),
        json!({"requestId":"","path":valid}),
        json!({"requestId":"bad3","path":valid,"trustd":true}),
        json!([]),
    ] {
        let error = server
            .request(
                &server.token,
                "project.register",
                args,
                StatusCode::BAD_REQUEST,
            )
            .await;
        assert_eq!(error["error"]["code"], "invalid_params");
    }
    let cli_failure = binary()
        .env("MISO_URL", &server.base)
        .env("MISO_TOKEN", &server.token)
        .args(["api", "call", "unknown.method"])
        .spawn()
        .unwrap();
    let failed = timeout(LIMIT, cli_failure.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!failed.status.success());
    assert!(failed.stdout.is_empty());
    let diagnostic = String::from_utf8_lossy(&failed.stderr);
    assert!(diagnostic.contains("method_not_found"));
    assert!(!diagnostic.contains(&server.token));
    let unknown = server
        .request(
            &server.token,
            "unknown.method",
            json!({}),
            StatusCode::NOT_FOUND,
        )
        .await;
    assert_eq!(unknown["error"]["code"], "method_not_found");
    let hello = server.ok("server.hello", json!({})).await;
    let limit = usize::try_from(hello["maxRequestBytes"].as_u64().unwrap()).unwrap();
    assert!(limit <= 16 * 1024 * 1024);
    let too_large = server
        .client
        .post(server.route("api.list"))
        .bearer_auth(&server.token)
        .body(vec![b' '; limit + 1])
        .send()
        .await
        .unwrap();
    assert_eq!(too_large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        too_large.json::<Value>().await.unwrap()["error"]["code"],
        "request_too_large"
    );
    server
        .request(
            &server.token,
            "client.issue",
            json!({"requestId":"admin","scopes":["admin"]}),
            StatusCode::BAD_REQUEST,
        )
        .await;
    let token = server
        .ok("client.issue", json!({"requestId":"run","scopes":["run"]}))
        .await;
    let runner = token["token"].as_str().unwrap();
    server
        .request(runner, "project.list", json!({}), StatusCode::FORBIDDEN)
        .await;
    let denied = server
        .client
        .get(server.route("events"))
        .bearer_auth(runner)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        server.ok("project.list", json!({})).await["projects"],
        json!([])
    );
    server.process.kill().await.unwrap();
}

// SSE events can cross HTTP frame boundaries or share a single frame.
struct Events {
    response: Response,
    buffered: Vec<u8>,
}
impl Events {
    async fn open(server: &Server, token: &str) -> Self {
        Self::open_route(server, token, "events").await
    }

    async fn open_route(server: &Server, token: &str, route: &str) -> Self {
        let response = server
            .client
            .get(server.route(route))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/event-stream")
        );
        let mut stream = Self {
            response,
            buffered: Vec::new(),
        };
        assert_eq!(stream.next().await.unwrap(), ("ready".into(), json!({})));
        stream
    }
    async fn next(&mut self) -> Option<(String, Value)> {
        loop {
            if let Some(end) = self.buffered.windows(2).position(|w| w == b"\n\n") {
                let message = String::from_utf8(self.buffered.drain(..end + 2).collect()).unwrap();
                let mut event = None;
                let mut data = None;
                for line in message.lines() {
                    if let Some(name) = line.strip_prefix("event:") {
                        event = Some(name.trim().to_owned())
                    }
                    if let Some(payload) = line.strip_prefix("data:") {
                        data = Some(serde_json::from_str(payload).unwrap())
                    }
                }
                if let Some(name) = event {
                    return Some((name, data.unwrap()));
                }
                continue;
            }
            self.buffered
                .extend_from_slice(&self.response.chunk().await.unwrap()?);
        }
    }
}

#[tokio::test]
async fn only_text_subscribers_receive_message_text_in_place_of_hints() {
    let root = tempdir().unwrap();
    let mut server = Server::start(&root.path().join("profile")).await;
    let mut default = Events::open(&server, &server.token).await;
    let mut disabled = Events::open_route(&server, &server.token, "events?text=false").await;
    let mut live = Events::open_route(&server, &server.token, "events?text=true").await;
    let receipt = server
        .ok(
            "thread.start",
            json!({
                "requestId":"echo", "agent":"fake", "prompt":"π🙂"
            }),
        )
        .await;

    let mut message = String::new();
    while message != "π🙂" {
        let (kind, data) = live.next().await.unwrap();
        for stream in [&mut default, &mut disabled] {
            assert_eq!(stream.next().await.unwrap(), ("changed".into(), json!({})));
        }
        match kind.as_str() {
            "changed" => assert_eq!(data, json!({})),
            "text" => {
                assert_eq!(data["threadId"], receipt["threadId"]);
                assert_eq!(data["turnId"], receipt["turnId"]);
                assert!(data["entryId"].is_string());
                assert!(data["position"].is_u64());
                assert_eq!(data["offset"], message.len());
                message.push_str(data["text"].as_str().unwrap());
                assert!("π🙂".starts_with(&message));
            }
            _ => panic!("unexpected event {kind}"),
        }
    }
    server.process.kill().await.unwrap();
}

#[tokio::test]
async fn events_respect_scope_reconnect_and_revocation() {
    let temp = tempdir().unwrap();
    let mut server = Server::start(&temp.path().join("profile")).await;
    let home = temp.path().join("visible");
    let private = temp.path().join("private");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&private).unwrap();
    let id = server
        .ok("project.register", json!({"requestId":"p","path":home}))
        .await["projectId"]
        .clone();
    let issue = json!({"requestId":"issue","scopes":["read"],"projectId":id});
    let grant = server.ok("client.issue", issue.clone()).await;
    let reader = grant["token"].as_str().unwrap();
    for global in ["account.list", "preferences.read"] {
        server
            .request(reader, global, json!({}), StatusCode::FORBIDDEN)
            .await;
    }
    let mut events = Events::open(&server, reader).await;
    server
        .ok(
            "project.register",
            json!({"requestId":"hidden","path":private}),
        )
        .await;
    let bind = json!({"requestId":"bind","projectId":id,"path":home,"trusted":true});
    server
        .request(reader, "project.bind", bind.clone(), StatusCode::FORBIDDEN)
        .await;
    server.ok("project.bind", bind).await;
    assert_eq!(
        events.next().await.unwrap(),
        ("changed".into(), json!({"projectId":id}))
    );
    drop(events);
    let mut reconnected = Events::open(&server, reader).await;
    let visible = server
        .request(reader, "project.list", json!({}), StatusCode::OK)
        .await;
    assert_eq!(visible["projects"].as_array().unwrap().len(), 1);
    assert_eq!(visible["projects"][0]["projectId"], id);
    assert_eq!(visible["projects"][0]["trusted"], true);
    server
        .ok(
            "client.revoke",
            json!({"requestId":"revoke","clientId":grant["clientId"]}),
        )
        .await;
    assert!(reconnected.next().await.is_none());
    // Retrieving an old receipt must never re-grant access.
    assert!(server.ok("client.issue", issue).await == grant);
    server
        .request(reader, "project.list", json!({}), StatusCode::UNAUTHORIZED)
        .await;
    let rejected = server
        .client
        .get(server.route("events"))
        .bearer_auth(reader)
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    server.process.kill().await.unwrap();
}

impl Server {
    async fn project(&self, folder: &Path, request: &str) -> Value {
        fs::create_dir(folder).unwrap();
        self.ok(
            "project.register",
            json!({"requestId":request,"path":folder,"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }

    async fn grant(&self, project: &Value, client: &str, scopes: &[&str]) -> String {
        self.ok(
            "client.issue",
            json!({"requestId":client,"projectId":project,"scopes":scopes}),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn read(&self, receipt: &Value) -> Value {
        self.ok("thread.read", json!({"threadId":receipt["threadId"]}))
            .await
    }
}

impl Events {
    // Exactly the public refresh flow. If a write races the read, the pending
    // notification is either redundant or wakes the reader for the newer state.
    async fn until(
        &mut self,
        server: &Server,
        receipt: &Value,
        ready: impl Fn(&Value) -> bool,
    ) -> Value {
        timeout(LIMIT, async {
            loop {
                let snapshot = server.read(receipt).await;
                assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
                if ready(&snapshot) {
                    return snapshot;
                }
                let (event, _) = self.next().await.expect("unexpected end of stream");
                assert_eq!(event, "changed");
            }
        })
        .await
        .expect("thread did not reach requested state")
    }
}

#[tokio::test]
async fn independent_clients_race_one_approval_and_follow_up() {
    let temp = tempdir().unwrap();
    let mut server = Server::start(&temp.path().join("profile")).await;
    let project = server.project(&temp.path().join("project"), "p").await;
    let other = server.project(&temp.path().join("other"), "q").await;
    let reader = server.grant(&project, "read", &["read"]).await;
    let outsider = server
        .grant(&other, "outside", &["read", "run", "approve"])
        .await;
    let a = server.grant(&project, "a", &["approve"]).await;
    let b = server.grant(&project, "b", &["approve"]).await;
    let mut start = server.example("thread.start").await;
    start["projectId"] = project.clone();
    let mut events = Events::open(&server, &reader).await;
    let (receipt, retry) = tokio::join!(
        server.ok("thread.start", start.clone()),
        server.ok("thread.start", start)
    );
    assert_eq!(receipt, retry);
    assert!(receipt["turnId"].is_string() && receipt["threadId"].is_string());
    let (changed, hint) = events.next().await.unwrap();
    assert_eq!(changed, "changed");
    assert_eq!(hint["projectId"], project);
    let thread = json!({"threadId":receipt["threadId"]});
    server
        .request(
            &outsider,
            "thread.read",
            thread.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
    let waiting = events
        .until(&server, &receipt, |s| s["thread"]["status"] == "waiting")
        .await;
    let scoped = server
        .request(&reader, "thread.read", thread.clone(), StatusCode::OK)
        .await;
    assert_eq!(scoped["entries"], waiting["entries"]);
    assert_eq!(scoped["thread"]["threadId"], receipt["threadId"]);
    assert_eq!(waiting["turns"].as_array().unwrap().len(), 1);
    assert_eq!(waiting["pending"].as_array().unwrap().len(), 1);
    let pending = &waiting["pending"][0];
    assert_eq!(pending["cwd"], "No project access");
    assert_eq!(pending["turnId"], receipt["turnId"]);
    assert_eq!(pending["scope"], "once");
    assert_eq!(pending["choices"], json!(["allowOnce", "deny"]));
    let mut yes = server.example("approval.respond").await;
    yes["decision"] = json!("allowOnce");
    yes["threadId"] = receipt["threadId"].clone();
    yes["turnId"] = receipt["turnId"].clone();
    yes["approvalId"] = pending["approvalId"].clone();
    server
        .request(
            &reader,
            "approval.respond",
            yes.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
    server
        .request(
            &outsider,
            "approval.respond",
            yes.clone(),
            StatusCode::FORBIDDEN,
        )
        .await;
    // Separate clients may choose the same request ID. Both decisions
    // must reach the approval gate even when their request IDs match.
    let mut no = yes.clone();
    no["decision"] = json!("deny");
    let (first, second) = tokio::join!(
        server.post(&a, "approval.respond", yes.clone()),
        server.post(&b, "approval.respond", no.clone())
    );
    let allowed = first.0.is_success();
    let (winner, loser, actor, decision) = if allowed {
        (first, second, a, yes)
    } else {
        (second, first, b, no)
    };
    assert_eq!(winner.0, StatusCode::OK);
    assert_eq!(loser.0, StatusCode::CONFLICT);
    assert_eq!(loser.1["error"]["code"], "stale_approval");
    assert_eq!(
        server
            .request(&actor, "approval.respond", decision, StatusCode::OK)
            .await,
        winner.1
    );
    let resolved = events
        .until(&server, &receipt, |s| {
            matches!(s["thread"]["status"].as_str(), Some("completed" | "failed"))
        })
        .await;
    assert_eq!(resolved["thread"]["status"], "completed");
    assert_eq!(resolved["pending"], json!([]));
    let tools = resolved["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == "tool")
        .map(|item| item["output"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(tools, [if allowed { "approved" } else { "denied" }]);

    let follow = json!({"requestId":"echo","threadId":receipt["threadId"],"prompt":"hello"});
    let next = server.ok("turn.start", follow.clone()).await;
    assert_eq!(next["threadId"], receipt["threadId"]);
    assert_ne!(next["turnId"], receipt["turnId"]);
    assert_eq!(next, server.ok("turn.start", follow).await);
    let done = events
        .until(&server, &next, |s| s["thread"]["status"] == "completed")
        .await;
    assert!(done["seq"].as_i64().unwrap() > waiting["seq"].as_i64().unwrap());
    assert_eq!(done["turns"].as_array().unwrap().len(), 2);
    let items = done["entries"].as_array().unwrap();
    let replies: Vec<_> = items
        .iter()
        .filter(|item| item["turnId"] == next["turnId"] && item["role"] == "assistant")
        .collect();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["text"], "hello");

    let mut page = thread;
    page["limit"] = json!(1);
    let latest = server.ok("thread.read", page.clone()).await;
    // Pagination keeps each turn whole, including any tool activity.
    assert_eq!(latest["turns"].as_array().unwrap().len(), 1);
    assert_eq!(latest["turns"][0]["turnId"], next["turnId"]);
    assert!(latest["before"].is_number());
    page["before"] = latest["before"].clone();
    let older = server.ok("thread.read", page).await;
    assert_eq!(older["turns"][0]["turnId"], receipt["turnId"]);
    assert_eq!(older["before"], Value::Null);
    let mut combined = older["entries"].as_array().unwrap().clone();
    combined.extend_from_slice(latest["entries"].as_array().unwrap());
    assert_eq!(&combined, items);
    server.process.kill().await.unwrap();
}

fn waiting_text(snapshot: &Value) -> bool {
    snapshot["thread"]["status"] == "running"
        && snapshot["entries"].as_array().unwrap().iter().any(|item| {
            item["turnId"] == snapshot["thread"]["turnId"]
                && item["role"] == "assistant"
                && item["text"].as_str().is_some_and(|s| s.contains("waiting"))
        })
}

#[tokio::test]
async fn cancel_and_recover_interrupted_work_without_redispatch() {
    let temp = tempdir().unwrap();
    let profile = temp.path().join("profile");
    let mut server = Server::start(&profile).await;
    let folder = temp.path().join("demo");
    fs::create_dir(&folder).unwrap();
    let project = server
        .ok("project.register", json!({"requestId":"p","path":folder}))
        .await["projectId"]
        .clone();
    let start = json!({"requestId":"initial","projectId":project,"agent":"fake","access":"read","prompt":"wait"});
    let refused = server
        .request(
            &server.token,
            "thread.start",
            start.clone(),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(refused["error"]["code"], "untrusted");
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    server
        .ok(
            "project.bind",
            json!({"requestId":"trust","projectId":project,"path":folder,"trusted":true}),
        )
        .await;
    let mut events = Events::open(&server, &server.token).await;
    let first = server.ok("thread.start", start).await;
    events.until(&server, &first, waiting_text).await;
    let mut follow = server.example("turn.start").await;
    follow["threadId"] = first["threadId"].clone();
    let busy = server
        .request(
            &server.token,
            "turn.start",
            follow.clone(),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(busy["error"]["code"], "busy");
    let mut cancel = server.example("turn.cancel").await;
    cancel["threadId"] = first["threadId"].clone();
    cancel["turnId"] = first["turnId"].clone();
    server.ok("turn.cancel", cancel).await;
    let cancelled = events
        .until(&server, &first, |s| s["thread"]["status"] == "cancelled")
        .await;
    assert_eq!(cancelled["pending"], json!([]));

    let second = server.ok("turn.start", follow.clone()).await;
    let before = events.until(&server, &second, waiting_text).await;
    // Text is saved about once a second. Nothing else writes now, so a newer
    // revision is that save, unless it came before the read above.
    for _ in 0..40 {
        if server.read(&second).await["seq"] != before["seq"] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut stale = first.clone();
    stale["requestId"] = json!("stop-old-turn");
    let result = server
        .request(&server.token, "turn.cancel", stale, StatusCode::CONFLICT)
        .await;
    assert_eq!(result["error"]["code"], "stale_turn");
    let ask = json!({"requestId":"pending","projectId":project,"agent":"fake","prompt":"ask","access":"edit"});
    let pending = server.ok("thread.start", ask).await;
    let approval = events
        .until(&server, &pending, |s| s["thread"]["status"] == "waiting")
        .await;
    let expired = json!({"requestId":"late","threadId":pending["threadId"],"turnId":pending["turnId"],
        "approvalId":approval["pending"][0]["approvalId"],"decision":"allowOnce"});
    drop(events);
    server.process.kill().await.unwrap();
    let mut restarted = Server::start(&profile).await;
    let _fresh = Events::open(&restarted, &restarted.token).await;
    assert_eq!(restarted.ok("turn.start", follow).await, second);
    let after = restarted.read(&second).await;
    assert_eq!(after["thread"]["status"], "interrupted");
    assert_eq!(after["pending"], json!([]));
    assert_eq!(after["turns"].as_array().unwrap().len(), 2);
    assert_eq!(after["entries"], before["entries"]);
    let recovered = restarted.read(&pending).await;
    assert_eq!(recovered["thread"]["status"], "interrupted");
    assert_eq!(recovered["pending"], json!([]));
    let rejected = restarted
        .request(
            &restarted.token,
            "approval.respond",
            expired,
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(rejected["error"]["code"], "stale_approval");
    restarted.process.kill().await.unwrap();
}

// The acceptance flow uses processes that do not link the server library.
// Only the fixture prepares Git or changes files. Both clients use HTTP.
#[tokio::test]
async fn cli_exits_python_reconnects_and_cli_reads_the_same_review() {
    let root = tempdir().unwrap();
    let folder = root.path().join("demo");
    fs::create_dir(&folder).unwrap();
    let init = Command::new("/usr/bin/git")
        .env_clear()
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(&folder)
        .args(["init", "--quiet", "--template="])
        .status()
        .await
        .unwrap();
    assert!(init.success());
    let mut server = Server::start(&root.path().join("profile")).await;
    let project = server
        .cli(
            &["call", "project.register", "-"],
            Some(&json!({"requestId":"demo","path":folder,"trusted":true}).to_string()),
        )
        .await;
    let project_id = &project["projectId"];
    let start = json!({"requestId":"initial","agent":"fake","prompt":"ask","access":"edit","projectId":project_id});
    let receipt = server
        .cli(&["call", "thread.start", "-"], Some(&start.to_string()))
        .await;
    let thread_id = receipt["threadId"].as_str().unwrap();
    let issued = server
        .ok(
            "client.issue",
            json!({"requestId":"watch","scopes":["read","approve"],"projectId":project_id}),
        )
        .await;
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/approval_client.py");
    let client = || {
        let mut cli = Command::new("python3");
        cli.env_clear()
            .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
            .env("MISO_URL", &server.base)
            .env("MISO_TOKEN", issued["token"].as_str().unwrap())
            .args(["-I", "-S", "-B"])
            .arg(&script)
            .arg(thread_id)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        cli
    };
    let mut observer = client()
        .spawn()
        .expect("Python 3.9+ for the independent client");
    let mut lines = BufReader::new(observer.stdout.take().unwrap()).lines();
    // A read-only observer may exit at any time without deciding the approval.
    timeout(LIMIT, async {
        loop {
            let line = lines.next_line().await.unwrap().expect("watcher snapshot");
            let event: Value = serde_json::from_str(&line).unwrap();
            if event["data"]["thread"]["status"] == "waiting" {
                assert_eq!(event["data"]["pending"][0]["action"]["kind"], "demo");
                break;
            }
        }
    })
    .await
    .unwrap();
    observer.kill().await.unwrap();
    fs::write(folder.join("demo.txt"), "turn-local fixture edit\n").unwrap();
    let mut reviewer = client().arg("review").spawn().unwrap();
    feed(&mut reviewer, "deny").await;
    let output = timeout(LIMIT, reviewer.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let events: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let snapshot = events
        .iter()
        .rev()
        .find(|item| item["type"] == "snapshot")
        .unwrap();
    assert_eq!(snapshot["data"]["thread"]["status"], "completed");
    assert_eq!(snapshot["data"]["entries"][1]["output"], "denied");
    let params = json!({"threadId":thread_id}).to_string();
    let last = server.cli(&["call", "thread.read", &params], None).await;
    assert_eq!(snapshot["data"], last);
    let review = server.cli(&["call", "changes.diff", &params], None).await;
    assert_eq!(events.last().unwrap()["type"], "review");
    assert_eq!(events.last().unwrap()["data"], review);
    assert!(
        review["files"][0]["patch"]
            .as_str()
            .unwrap()
            .contains("turn-local fixture edit")
    );
    server.process.kill().await.unwrap();
}
