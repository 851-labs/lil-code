//! End-to-end scripted provider tests. The only executables passed to the
//! server are the two checked-in protocol peers. No model traffic is enabled.
use std::{fs, path::Path, process::Stdio, time::Duration};

use futures_util::TryStreamExt;
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use tokio_util::io::StreamReader;

const LIMIT: Duration = Duration::from_secs(15);
const SAMPLE: &str = "local-synthetic-test-key";
const INVALID: &str = "local-invalid-test-key";
const BIN: &str = env!("CARGO_BIN_EXE_lil-code");

fn prerequisites() -> bool {
    let sandbox = if cfg!(target_os = "macos") {
        Path::new("/usr/bin/sandbox-exec").is_file()
    } else {
        cfg!(target_os = "linux")
            && ["/usr/bin/bwrap", "/bin/bwrap"]
                .iter()
                .any(|p| Path::new(p).is_file())
    };
    let node = ["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file());
    if !(sandbox && node) {
        eprintln!("Skipping scripted provider test. Requires Node and sandbox-exec or Bubblewrap.");
    }
    sandbox && node
}

struct Server {
    child: Child,
    client: Client,
    base: String,
    token: String,
}

impl Server {
    async fn boot(profile: &Path) -> Self {
        Self::isolated(profile, false).await
    }

    async fn isolated(profile: &Path, network: bool) -> Self {
        let scripted = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut child = Command::new(BIN)
            .env_clear()
            .env("HOME", profile.parent().unwrap())
            .args(["serve", "--profile"])
            .arg(profile)
            .args(["--port", "0", "--passphrase-stdin", "--print-token"])
            .arg("--codex")
            .arg(scripted.join("codex.mjs"))
            .args(network.then_some("--provider-network"))
            .arg("--opencode")
            .arg(scripted.join("opencode.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"synthetic private profile passphrase\n")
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
        let startup: Value = serde_json::from_str(&line).unwrap();
        let base = startup["url"].as_str().unwrap().to_owned();
        assert!(base.starts_with("http://127.0.0.1:"));
        Self {
            child,
            base,
            token: startup["token"].as_str().unwrap().into(),
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
        }
    }

    async fn request(&self, method: &str, body: Value, expected: StatusCode) -> Value {
        self.request_as(&self.token, method, body, expected).await
    }
    async fn request_as(
        &self,
        token: &str,
        method: &str,
        mut body: Value,
        expected: StatusCode,
    ) -> Value {
        if matches!(
            method,
            "thread.start"
                | "turn.start"
                | "turn.cancel"
                | "approval.respond"
                | "account.save"
                | "account.remove"
                | "account.bind"
                | "project.register"
                | "client.issue"
                | "client.revoke"
        ) {
            body["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let res = self
            .client
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = res.status();
        let raw = res.text().await.unwrap();
        for forbidden in [
            SAMPLE,
            INVALID,
            "private provider error",
            "wrong session",
            "old transcript",
            "WRONG",
            "sample-codex-thread",
            "ses_fixture",
        ] {
            assert!(
                !raw.contains(forbidden),
                "{method} leaked private or unrelated provider data"
            );
        }
        let out: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(status, expected, "{method} {:?}", out["error"]["code"]);
        out
    }
    async fn ok(&self, method: &str, body: Value) -> Value {
        self.request(method, body, StatusCode::OK).await
    }
    async fn next(&self, thread: &Value, prompt: &str) -> Value {
        self.ok(
            "turn.start",
            json!({"threadId":thread["threadId"],"prompt":prompt}),
        )
        .await
    }
    async fn until(&self, receipt: &Value, target: &str) -> Value {
        timeout(LIMIT, async {
            // Reconnect like a real client. No polling or assumptions about
            // how HTTP chunks divide the server's SSE frames.
            let stream = self
                .client
                .get(format!("{}/v1/events", self.base))
                .bearer_auth(&self.token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes_stream()
                .map_err(std::io::Error::other);
            let mut lines = StreamReader::new(stream).lines();
            let mut expected_event = "ready";
            loop {
                let line = lines.next_line().await.unwrap().expect("SSE ended");
                let Some(event) = line.strip_prefix("event:") else {
                    continue;
                };
                assert_eq!(event.trim(), expected_event);
                let data = lines.next_line().await.unwrap().expect("missing SSE data");
                let hint: Value =
                    serde_json::from_str(data.strip_prefix("data:").unwrap()).unwrap();
                let snapshot = self
                    .ok(
                        "thread.read",
                        json!({"threadId":receipt["threadId"],"limit":1}),
                    )
                    .await;
                assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
                // Provider contents and native session IDs stay off the wire
                // in SSE hints. Only the scoped read returns transcript data.
                let project_hint = json!({"projectId": snapshot["thread"]["projectId"]});
                assert!(hint == json!({}) || (expected_event == "changed" && hint == project_hint));
                expected_event = "changed";
                let status = snapshot["thread"]["status"].as_str().unwrap();
                if status == target && (target != "running" || text(&snapshot) == "waiting") {
                    return snapshot;
                }
                assert!(
                    matches!(status, "running" | "waiting" | "stopping"),
                    "expected {target}, got {status}, error {:?}",
                    snapshot["turns"][0]["error"]
                );
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {target}"))
    }
    async fn reply(&self, thread: &Value, prompt: &str, expected: &str) -> Value {
        let receipt = self.next(thread, prompt).await;
        let result = self.until(&receipt, "completed").await;
        assert_eq!(text(&result), expected, "{prompt}");
        assert_eq!(result["pending"], json!([]));
        result
    }
}

fn text(snapshot: &Value) -> String {
    snapshot["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "assistant")
        .map(|item| item["text"].as_str().unwrap())
        .collect()
}

async fn exercise(agent: &str) {
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let profile = root.path().join("state");
    let cwd = root.path().join("demo");
    fs::create_dir(&cwd).unwrap();
    let cwd = cwd.canonicalize().unwrap();
    let mut server = Server::boot(&profile).await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
    let account = server
        .ok("account.save", json!({"agent":agent,"name":"Scripted"}))
        .await;
    let id = &account["accountId"];
    let codex = agent == "codex";
    let mut start = json!({
        "projectId": project["projectId"], "access": "edit",
        "agent": agent, "accountId": id,
        "prompt": if codex { "early" } else { "hello" }
    });
    if !codex {
        start["model"] = json!("openai/test")
    }
    let error = server
        .request("thread.start", start.clone(), StatusCode::CONFLICT)
        .await;
    assert_eq!(error["error"]["code"], "reauth_required");
    let mut mismatched = start.clone();
    mismatched["agent"] = json!(if codex { "opencode" } else { "codex" });
    mismatched["model"] = json!("openai/test");
    let error = server
        .request("thread.start", mismatched, StatusCode::CONFLICT)
        .await;
    assert_eq!(error["error"]["code"], "account_mismatch");
    let account_with =
        |key: &str| json!({"agent": agent, "name": "Scripted", "accountId": id, "credential": key});
    if codex {
        server.ok("account.save", account_with(INVALID)).await;
        let rejected = server.ok("thread.start", start.clone()).await;
        let failure = server.until(&rejected, "failed").await;
        assert_eq!(failure["turns"][0]["error"], "reauth_required");
        assert!(text(&failure).is_empty());
    }
    server.ok("account.save", account_with(SAMPLE)).await;
    let mut unsupported = start.clone();
    unsupported["effort"] = json!("max");
    server
        .request("thread.start", unsupported, StatusCode::BAD_REQUEST)
        .await;
    if codex {
        start["effort"] = json!("high");
    }
    let receipt = server.ok("thread.start", start.clone()).await;
    let first = server.until(&receipt, "completed").await;
    assert_eq!(text(&first), if codex { "🚀" } else { "echo: hello" });
    assert_eq!(first["thread"]["accountId"], *id);
    assert_eq!(first["thread"]["effort"], start["effort"]);

    // A fresh server and a fresh provider process must recover the native
    // session ID without re-submitting the original prompt.
    server.child.kill().await.unwrap();
    server = Server::boot(&profile).await;
    server.reply(&receipt, "resume-check", "resumed").await;
    server
        .reply(&receipt, "split", "before [redacted] after")
        .await;
    let tools = server.reply(&receipt, "tools", "done").await;
    let expected = if codex {
        "sample tests passed"
    } else {
        "test output"
    };
    assert!(tools["items"].as_array().unwrap().iter().any(|item| {
        item["role"] == "tool" && item["text"].as_str().unwrap().contains(expected)
    }));

    let ask = if codex { "ask" } else { "approve" };
    let denied = if codex { "decline" } else { "denied" };
    for (decision, expected) in [
        ("allowOnce", if codex { "accept" } else { "approved" }),
        ("deny", denied),
        ("cancel", ""),
    ] {
        let turn = server.next(&receipt, ask).await;
        let snapshot = server.until(&turn, "waiting").await;
        let action = &snapshot["pending"][0];
        assert_eq!(action["threadId"], receipt["threadId"]);
        assert_eq!(action["turnId"], turn["turnId"]);
        assert_eq!(action["agent"], agent);
        assert_eq!(action["scope"], "once");
        assert_eq!(action["choices"], json!(["allowOnce", "deny"]));
        assert_eq!(action["action"]["command"], "make test");
        assert_eq!(action["action"]["cwd"], json!(cwd));
        let cancelling = decision == "cancel";
        let answer = json!({
            "threadId": turn["threadId"], "turnId": turn["turnId"],
            "approvalId": action["approvalId"],
            "decision": if cancelling { "allowOnce" } else { decision }
        });
        let done = if cancelling {
            server.ok("turn.cancel", turn.clone()).await;
            server.until(&turn, "cancelled").await
        } else {
            server.ok("approval.respond", answer.clone()).await;
            server.until(&turn, "completed").await
        };
        assert_eq!(done["pending"], json!([]));
        assert_eq!(text(&done), expected);
        let stale = server
            .request("approval.respond", answer, StatusCode::CONFLICT)
            .await;
        assert_eq!(stale["error"]["code"], "stale_approval");
    }
    if codex {
        server.reply(&receipt, "suffix", "partial").await;
        for name in [
            "ask-session",
            "ask-broad",
            "ask-outside",
            "ask-stale",
            "ask-root",
            "ask-network",
            "ask-unknown",
            "ask-missing-start",
            "ask-mismatch",
            "ask-stdin",
            "ask-replaced",
            "ask-file-replaced",
            "ask-patch-updated",
        ] {
            server.reply(&receipt, name, denied).await;
        }
        server.reply(&receipt, "ask-resolved", "withdrawn").await;
        let edit = server.next(&receipt, "ask-file").await;
        let snapshot = server.until(&edit, "waiting").await;
        let approval = &snapshot["pending"][0];
        assert_eq!(approval["action"]["kind"], "fileChange");
        assert_eq!(approval["action"]["changes"][0]["path"], "README.md");
        assert_eq!(approval["action"]["changes"][0]["diff"], "+sample\n");
        server
            .ok(
                "approval.respond",
                json!({
                    "threadId": edit["threadId"], "turnId": edit["turnId"],
                    "approvalId": approval["approvalId"], "decision": "allowOnce"
                }),
            )
            .await;
        assert_eq!(text(&server.until(&edit, "completed").await), "accept");
    } else {
        for name in ["permanent", "stale", "withdrawn", "amended", "terminal"] {
            server.reply(&receipt, name, denied).await;
        }
        server.reply(&receipt, "unsupported", "unsupported").await;
        let mut unknown = start.clone();
        unknown["model"] = json!("openai/not-advertised");
        let failed = server.ok("thread.start", unknown).await;
        let invalid = server.until(&failed, "failed").await;
        assert_eq!(invalid["turns"][0]["error"], "model_unavailable");
        fs::write(cwd.join("fixture-expired"), "fake timeout").unwrap();
        let lost = server.next(&receipt, "do not replay").await;
        let invalid = server.until(&lost, "failed").await;
        assert_eq!(invalid["turns"][0]["error"], "resume_unavailable");
        assert!(text(&invalid).is_empty());
        fs::remove_file(cwd.join("fixture-expired")).unwrap();
        server.reply(&receipt, "resume-check", "resumed").await;
        let failure = server.next(&receipt, "error").await;
        let snapshot = server.until(&failure, "failed").await;
        assert_eq!(snapshot["turns"][0]["error"], "reauth_required");
    }

    // A visible partial answer remains readable even when cancelled.
    let live = server.next(&receipt, "wait").await;
    server.until(&live, "running").await;
    server.ok("turn.cancel", live.clone()).await;
    let cancelled = server.until(&live, "cancelled").await;
    assert_eq!(text(&cancelled), "waiting");
    let interruption = server
        .next(&receipt, if codex { "interrupted" } else { "cancelled" })
        .await;
    server.until(&interruption, "interrupted").await;
    for prompt in ["crash", if codex { "bad-terminal" } else { "malformed" }] {
        let failed = server.next(&receipt, prompt).await;
        let snapshot = server.until(&failed, "failed").await;
        assert_eq!(snapshot["turns"][0]["error"], "worker_failed");
    }
    server.reply(&receipt, "resume-check", "resumed").await;

    start["access"] = json!("read");
    start["prompt"] = json!(ask);
    let read_only = server.ok("thread.start", start).await;
    assert_eq!(text(&server.until(&read_only, "completed").await), denied);
    server.ok("account.remove", json!({"accountId":id})).await;
    let rejected = server
        .request(
            "turn.start",
            json!({"threadId":receipt["threadId"],"prompt":"after removal"}),
            StatusCode::NOT_FOUND,
        )
        .await;
    assert_eq!(rejected["error"]["code"], "not_found");
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn codex_scripted_turns() {
    exercise("codex").await;
}

#[tokio::test]
async fn opencode_scripted_turns() {
    exercise("opencode").await;
}

#[tokio::test]
async fn abrupt_server_death_ends_an_unresponsive_worker_before_restart() {
    use std::io::{ErrorKind, Read};
    use std::os::unix::fs::OpenOptionsExt;
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let profile = root.path().join("state");
    let cwd = root.path().join("fixture");
    fs::create_dir(&cwd).unwrap();
    // The worker's PID is scoped to its own namespace on Linux. Observe
    // process lifetime through an open FIFO instead, without looking up PIDs.
    let lease = cwd.join("fixture-lease");
    let created = Command::new("/usr/bin/mkfifo")
        .arg(&lease)
        .env_clear()
        .status()
        .await
        .unwrap();
    assert!(created.success());
    let mut reader = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(lease)
        .unwrap();
    let mut alive = || match reader.read(&mut [0; 1]) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => true,
        Ok(0) => false,
        other => panic!("unexpected lease read: {other:?}"),
    };
    let mut server = Server::boot(&profile).await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
    let account = server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Fixture","credential":SAMPLE}),
        )
        .await;
    let start = server
        .ok(
            "thread.start",
            json!({
                "agent":"codex","projectId":project["projectId"],"accountId":account["accountId"],
                "access":"edit","prompt":"orphan"
            }),
        )
        .await;
    server.until(&start, "running").await;
    assert!(alive(), "worker did not acquire the lease");
    server.child.kill().await.unwrap();
    timeout(Duration::from_secs(3), async {
        while alive() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("a live provider survived abrupt server shutdown");
    let mut restarted = Server::boot(&profile).await;
    let recovered = restarted.until(&start, "interrupted").await;
    assert_eq!(recovered["turns"][0]["error"], "worker_lost");
    restarted.reply(&start, "resume-check", "resumed").await;
    restarted.child.kill().await.unwrap();
}

#[tokio::test]
async fn running_a_provider_requires_a_named_account_and_project_grant() {
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let profile = root.path().join("state");
    let cwd = root.path().join("checkout");
    fs::create_dir(&cwd).unwrap();
    let mut server = Server::boot(&profile).await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
    let account = server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Test","credential":SAMPLE}),
        )
        .await;
    let other = server
        .ok("account.save", json!({"agent":"codex","name":"Other"}))
        .await;
    let id = &account["accountId"];
    let start =
        json!({"agent":"codex","projectId":project["projectId"],"accountId":id,"prompt":"hello"});
    let mut unsafe_input = start.clone();
    unsafe_input["prompt"] = json!(format!("accidentally pasted {SAMPLE}"));
    server
        .request("thread.start", unsafe_input, StatusCode::BAD_REQUEST)
        .await;
    for grant in [
        json!({"scopes":["run"],"accountId":id}),
        json!({"scopes":["read"],"accountId":id,"projectId":project["projectId"]}),
    ] {
        server
            .request("client.issue", grant, StatusCode::BAD_REQUEST)
            .await;
    }
    let mut issued = Vec::new();
    for allowed in [&Value::Null, &other["accountId"], id] {
        let grant = server
            .ok(
                "client.issue",
                json!({"projectId":project["projectId"],"scopes":["run"],"accountId":allowed}),
            )
            .await;
        issued.push(grant);
    }
    for grant in &issued[..2] {
        let token = grant["token"].as_str().unwrap();
        server
            .request_as(token, "thread.start", start.clone(), StatusCode::FORBIDDEN)
            .await;
    }
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    let token = issued[2]["token"].as_str().unwrap();
    let receipt = server
        .request_as(token, "thread.start", start.clone(), StatusCode::OK)
        .await;
    assert_eq!(text(&server.until(&receipt, "completed").await), "hello");
    let follow = json!({"threadId":receipt["threadId"],"prompt":"resume-check"});
    for grant in &issued[..2] {
        server
            .request_as(
                grant["token"].as_str().unwrap(),
                "turn.start",
                follow.clone(),
                StatusCode::FORBIDDEN,
            )
            .await;
    }
    server
        .request_as(token, "account.list", json!({}), StatusCode::FORBIDDEN)
        .await;
    let turn = server
        .request_as(token, "turn.start", follow.clone(), StatusCode::OK)
        .await;
    assert_eq!(text(&server.until(&turn, "completed").await), "resumed");
    server
        .ok("client.revoke", json!({"clientId":issued[2]["clientId"]}))
        .await;
    server
        .request_as(token, "turn.start", follow, StatusCode::UNAUTHORIZED)
        .await;
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn local_login_is_owner_only_and_cannot_fall_back_to_a_key() {
    let root = tempdir().unwrap();
    let cwd = root.path().join("demo");
    fs::create_dir(&cwd).unwrap();
    let server = Server::isolated(&root.path().join("profile"), true).await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
    let account = server
        .ok("account.save", json!({"name":"Personal","agent":"codex"}))
        .await;
    let id = &account["accountId"];
    let select = json!({"accountId":id,"connected":true});
    let grant = server
        .ok(
            "client.issue",
            json!({"projectId":project["projectId"],"accountId":id,"scopes":["run"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    server
        .request_as(token, "account.bind", select.clone(), StatusCode::FORBIDDEN)
        .await;
    assert_eq!(
        server.ok("account.bind", select).await["credentialStatus"],
        "localLogin"
    );
    let other = server
        .ok("account.save", json!({"name":"Other","agent":"codex"}))
        .await;
    let err = server
        .request(
            "account.bind",
            json!({"accountId":other["accountId"],"connected":true}),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(err["error"]["code"], "login_in_use");
    let rotate = json!({"name":"Personal","agent":"codex","accountId":id,"credential":SAMPLE});
    server
        .request("account.save", rotate.clone(), StatusCode::CONFLICT)
        .await;
    let mut start = json!({"agent":"codex","accountId":id,"projectId":project["projectId"],"prompt":"hello","access":"edit"});
    server
        .request("thread.start", start.clone(), StatusCode::BAD_REQUEST)
        .await;
    start["access"] = json!("read");
    server
        .request_as(token, "thread.start", start.clone(), StatusCode::FORBIDDEN)
        .await;
    let receipt = server.ok("thread.start", start).await;
    server
        .request_as(
            token,
            "queue.list",
            json!({"threadId":receipt["threadId"]}),
            StatusCode::FORBIDDEN,
        )
        .await;
    let steer = json!({"requestId":"native-steer","threadId":receipt["threadId"],"turnId":receipt["turnId"],"prompt":"redirect"});
    server
        .request_as(token, "turn.steer", steer, StatusCode::FORBIDDEN)
        .await;
    // This is a fresh HOME with no provider cache. No process should start.
    let result = server.until(&receipt, "failed").await;
    assert_eq!(result["turns"][0]["error"], "reauth_required");
    let retry = server.ok("turn.retry",json!({"requestId":"new-attempt","threadId":receipt["threadId"],"turnId":receipt["turnId"]})).await;
    assert_ne!(retry["threadId"], receipt["threadId"]);
    assert_eq!(retry["origin"]["providerContext"], "fresh");
    assert_eq!(
        server.until(&retry, "failed").await["turns"][0]["error"],
        "reauth_required"
    );
    server
        .ok("account.bind", json!({"accountId":id,"connected":false}))
        .await;
    server.ok("account.save", rotate).await;
    let error = server
        .request(
            "turn.start",
            json!({"threadId":receipt["threadId"],"prompt":"repeat"}),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(error["error"]["code"], "reauth_required");
}

#[tokio::test]
async fn claude_profiles_only_accept_local_sign_in() {
    let tmp = tempdir().unwrap();
    let server = Server::boot(&tmp.path().join("private")).await;
    let mut input = json!({"agent":"claude","name":"Local"});
    let account = server.ok("account.save", input.clone()).await;
    assert_eq!(account["provider"], "anthropic");
    assert_eq!(account["credentialStatus"], "reauthenticationRequired");
    let id = &account["accountId"];
    input["credential"] = json!(SAMPLE);
    input["accountId"] = id.clone();
    server
        .request("account.save", input, StatusCode::BAD_REQUEST)
        .await;
    let attached = server
        .ok("account.bind", json!({"accountId":id,"connected":true}))
        .await;
    assert_eq!(attached["credentialStatus"], "localLogin");
    let agents = server.ok("agent.list", json!({})).await;
    let claude = agents["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["agent"] == "claude")
        .unwrap();
    assert_eq!(claude["available"], false);
    assert_eq!(claude["requiresAccount"], true);
    server.ok("account.remove", json!({"accountId":id})).await;
    assert_eq!(
        server.ok("account.list", json!({})).await["accounts"],
        json!([])
    );
}
