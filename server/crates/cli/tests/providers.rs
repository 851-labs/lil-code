//! End-to-end scripted provider tests. The only executables passed to the
//! server are the two checked-in protocol peers. No model traffic is enabled.
#[path = "support/agents.rs"]
mod agents;
#[path = "providers/codex_failures.rs"]
mod codex_failures;
#[path = "providers/opencode_failures.rs"]
mod opencode_failures;
mod support;
#[path = "providers/workspace.rs"]
mod workspace;
use support::Server;

use std::{fs, path::Path, time::Duration};

use futures_util::TryStreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tempfile::tempdir;
use tokio::{io::AsyncBufReadExt, process::Command, time::timeout};
use tokio_util::io::StreamReader;

const LIMIT: Duration = Duration::from_secs(15);
const SAMPLE: &str = "local-synthetic-test-key";
const INVALID: &str = "local-invalid-test-key";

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

impl Server {
    async fn boot(profile: &Path) -> Self {
        Self::isolated(profile, false).await
    }

    async fn isolated(profile: &Path, network: bool) -> Self {
        let mut cmd = Self::command(profile);
        cmd.env("HOME", profile.parent().unwrap())
            .args(["--port", "0"])
            .arg("--codex")
            .arg(agents::fixture("codex.mjs"))
            .args(network.then_some("--provider-network"))
            .arg("--opencode")
            .arg(agents::fixture("opencode.mjs"));
        Self::spawn(cmd, "synthetic private profile passphrase", LIMIT).await
    }

    async fn request(&self, method: &str, body: Value, expected: StatusCode) -> Value {
        self.request_as(&self.owner, method, body, expected).await
    }
    async fn request_as(
        &self,
        token: &str,
        method: &str,
        mut body: Value,
        expected: StatusCode,
    ) -> Value {
        if body.get("requestId").is_none()
            && matches!(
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
            )
        {
            body["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let res = self.send(token, method, &body).await;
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
        self.until_as(&self.owner, receipt, target).await
    }
    async fn until_as(&self, token: &str, receipt: &Value, target: &str) -> Value {
        timeout(LIMIT, async {
            // Reconnect like a real client. No polling or assumptions about
            // how HTTP chunks divide the server's SSE frames.
            let stream = self
                .http
                .get(format!("{}/v1/events", self.base))
                .bearer_auth(token)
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
                    .request_as(
                        token,
                        "thread.read",
                        json!({"threadId":receipt["threadId"],"limit":1}),
                        StatusCode::OK,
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
    snapshot["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "assistant")
        .map(|item| item["text"].as_str().unwrap())
        .collect()
}

// Scripted no-access workers rendezvous in their own private HOME. Their
// working directory must stay empty, even when the thread names a project.
async fn worker_home(profile: &Path, receipt: &Value) -> std::path::PathBuf {
    let home = profile
        .join("workers")
        .join(receipt["threadId"].as_str().unwrap())
        .join("none/home");
    timeout(LIMIT, async {
        while !home.is_dir() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("worker home was not created");
    home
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
        .ok(
            "account.save",
            json!({"agent":agent,"name":"Scripted","auth":"apiKey"}),
        )
        .await;
    assert_eq!(account["auth"], "apiKey");
    let id = &account["accountId"];
    let codex = agent == "codex";
    let mut start = json!({
        "projectId": project["projectId"], "access": if codex { "none" } else { "edit" },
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
    // Direct command execution through the Codex process stays disabled
    // even for approved work. Only the owner's project tools can run it.
    let approval_thread = if codex {
        let direct = server.next(&receipt, "tools").await;
        let refused = server.until(&direct, "failed").await;
        assert_eq!(refused["turns"][0]["error"], "sandbox_unavailable");
        assert_eq!(refused["pending"], json!([]));
        server.reply(&receipt, "ask", "decline").await;
        server.reply(&receipt, "ask-file", "decline").await;
        assert!(!cwd.join("README.md").exists());
        let mut edit = start.clone();
        edit["access"] = json!("edit");
        edit["prompt"] = json!("hello");
        let editable = server.ok("thread.start", edit).await;
        let ready = server.until(&editable, "completed").await;
        assert_eq!(ready["thread"]["access"], "edit");
        editable
    } else {
        let tools = server.reply(&receipt, "tools", "done").await;
        assert!(tools["entries"].as_array().unwrap().iter().any(|item| {
            item["kind"] == "tool"
                && item["call"] == json!({"type":"command","command":null,"exitCode":null})
                && item["state"] == "completed"
                && item["output"] == "test output"
        }));
        receipt.clone()
    };

    let ask = if codex { "ask" } else { "approve" };
    let denied = if codex { "decline" } else { "denied" };
    for (decision, expected) in [
        ("allowOnce", if codex { "accept" } else { "approved" }),
        ("deny", denied),
        ("cancel", ""),
    ] {
        let turn = server.next(&approval_thread, ask).await;
        let snapshot = server.until(&turn, "waiting").await;
        let action = &snapshot["pending"][0];
        assert_eq!(action["threadId"], approval_thread["threadId"]);
        assert_eq!(action["turnId"], turn["turnId"]);
        assert_eq!(action["agent"], agent);
        assert_eq!(action["scope"], "once");
        assert_eq!(action["choices"], json!(["allowOnce", "deny"]));
        if codex {
            assert_eq!(action["action"]["command"], "node --version");
            assert_eq!(action["action"]["network"], false);
            assert_eq!(action["action"]["isolatedCopy"], true);
        } else {
            assert_eq!(action["action"]["command"], "make test");
        }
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
        // Even a thread that can request owner-approved changes must
        // decline the provider's native approvals and broader grants.
        for name in [
            "ask-session",
            "ask-broad",
            "ask-stale",
            "ask-root",
            "ask-network",
            "ask-unknown",
            "ask-stdin",
            "ask-file-native",
        ] {
            server.reply(&approval_thread, name, denied).await;
        }
        let edit = server.next(&approval_thread, "ask-file").await;
        let snapshot = server.until(&edit, "waiting").await;
        let approval = &snapshot["pending"][0];
        assert_eq!(approval["action"]["kind"], "fileChange");
        assert_eq!(approval["action"]["changes"][0]["path"], "README.md");
        assert_eq!(approval["action"]["changes"][0]["oldText"], Value::Null);
        assert_eq!(approval["action"]["changes"][0]["newText"], "sample\n");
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
        assert_eq!(
            fs::read_to_string(cwd.join("README.md")).unwrap(),
            "sample\n"
        );
        let read = server
            .ok(
                "turn.start",
                json!({"threadId":edit["threadId"],"prompt":"read","access":"read",
                "expectedHeadTurnId":edit["turnId"]}),
            )
            .await;
        let narrower = server.until(&read, "completed").await;
        assert_eq!(narrower["thread"]["access"], "read");
        let contents: Value = serde_json::from_str(&text(&narrower)).unwrap();
        assert_eq!(contents["text"], "sample\n");
        let pair = server
            .ok(
                "thread.read",
                json!({"threadId":read["threadId"],"limit":2}),
            )
            .await;
        assert_eq!(pair["turns"][0]["access"], "edit");
        assert_eq!(pair["turns"][1]["access"], "read");
        server
            .reply(
                &read,
                "advertised",
                r#"["list_files","read_file","search_files"]"#,
            )
            .await;
        server.reply(&read, "ask", denied).await;
        server.reply(&read, "ask-file", denied).await;
        assert_eq!(
            fs::read_to_string(cwd.join("README.md")).unwrap(),
            "sample\n"
        );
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
async fn an_account_can_chat_without_a_project_and_stays_outside_project_grants() {
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let profile = root.path().join("state");
    let mut server = Server::boot(&profile).await;
    let account = server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Fixture","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    let start = json!({"requestId":"first","accountId":account["accountId"],"prompt":"hello"});
    let receipt = server.ok("thread.start", start.clone()).await;
    let first = server.until(&receipt, "completed").await;
    assert_eq!(text(&first), "hello");
    let thread = &first["thread"];
    assert_eq!(thread.get("projectId"), Some(&Value::Null));
    assert_eq!(thread["path"], Value::Null);
    assert_eq!(thread["agent"], "codex");
    assert_eq!(thread["accountId"], account["accountId"]);
    assert_eq!(thread["access"], "none");
    assert_eq!(first["turns"][0]["access"], "none");
    assert_eq!(
        server.ok("project.list", json!({})).await["projects"],
        json!([])
    );
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([thread])
    );
    let path = root.path().join("project");
    fs::create_dir(&path).unwrap();
    let project = server
        .ok("project.register", json!({"path":path,"trusted":true}))
        .await;
    let grant = server
        .ok(
            "client.issue",
            json!({"projectId":project["projectId"],"scopes":["read"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let hidden = server
        .request_as(token, "thread.list", json!({}), StatusCode::OK)
        .await;
    assert_eq!(hidden["threads"], json!([]));
    let id = &receipt["threadId"];
    server
        .request_as(
            token,
            "thread.read",
            json!({"threadId":id}),
            StatusCode::FORBIDDEN,
        )
        .await;

    let mut follow = json!({"threadId":id,"prompt":"resume-check",
        "expectedHeadTurnId":receipt["turnId"]});
    for access in ["read", "edit"] {
        follow["access"] = json!(access);
        let rejected = server
            .request("turn.start", follow.clone(), StatusCode::BAD_REQUEST)
            .await;
        assert_eq!(rejected["error"]["code"], "invalid_params");
    }
    follow["projectId"] = project["projectId"].clone();
    server
        .request("turn.start", follow, StatusCode::BAD_REQUEST)
        .await;
    server.child.kill().await.unwrap();
    let mut server = Server::boot(&profile).await;
    assert_eq!(server.ok("thread.start", start).await, receipt);
    let resumed = server.reply(&receipt, "resume-check", "resumed").await;
    assert_eq!(resumed["thread"].get("projectId"), Some(&Value::Null));
    assert_eq!(resumed["thread"]["access"], "none");
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn an_account_only_client_can_run_and_read_just_its_folderless_conversations() {
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let mut server = Server::boot(&root.path().join("state")).await;
    let save =
        |name: &str| json!({"agent":"codex","name":name,"auth":"apiKey","credential":SAMPLE});
    let account = server.ok("account.save", save("Primary")).await;
    let id = &account["accountId"];
    let grant = server
        .ok(
            "client.issue",
            json!({"accountId":id,"scopes":["read","run"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let start = json!({"requestId":"chat","accountId":id,"prompt":"hello"});
    let chat = server
        .request_as(token, "thread.start", start.clone(), StatusCode::OK)
        .await;
    assert_eq!(
        server
            .request_as(token, "thread.start", start, StatusCode::OK)
            .await,
        chat
    );
    let completed = server.until_as(token, &chat, "completed").await;
    assert_eq!(text(&completed), "hello");
    assert_eq!(completed["thread"]["access"], "none");
    let query = json!({"threadId":chat["threadId"]});
    let follow = json!({"threadId":chat["threadId"],"prompt":"resume-check"});
    let mut escalation = follow.clone();
    escalation["access"] = json!("read");
    server
        .request_as(token, "turn.start", escalation, StatusCode::FORBIDDEN)
        .await;
    let next = server
        .request_as(token, "turn.start", follow, StatusCode::OK)
        .await;
    let resumed = server.until_as(token, &next, "completed").await;
    assert_eq!(text(&resumed), "resumed");

    // Another name on the same provider and a project on the same account
    // are both outside this grant, even if the project grants no file access.
    let other = server.ok("account.save", save("Other")).await;
    let path = root.path().join("checkout");
    fs::create_dir(&path).unwrap();
    let project = server.ok("project.register", json!({"path":path})).await;
    for outside in [
        json!({"accountId":other["accountId"],"prompt":"other account"}),
        json!({"accountId":id,"projectId":project["projectId"],"prompt":"other project"}),
    ] {
        server
            .request_as(
                token,
                "thread.start",
                outside.clone(),
                StatusCode::FORBIDDEN,
            )
            .await;
        let hidden = server.ok("thread.start", outside).await;
        server.until(&hidden, "completed").await;
        let thread = &hidden["threadId"];
        for (method, input) in [
            ("thread.read", json!({"threadId":thread})),
            ("turn.start", json!({"threadId":thread,"prompt":"hello"})),
        ] {
            server
                .request_as(token, method, input, StatusCode::FORBIDDEN)
                .await;
        }
    }
    let visible = server
        .request_as(token, "thread.list", json!({}), StatusCode::OK)
        .await;
    assert_eq!(visible["threads"], json!([resumed["thread"]]));
    let visible = server
        .request_as(token, "project.list", json!({}), StatusCode::OK)
        .await;
    assert_eq!(visible["projects"], json!([]));
    for method in ["account.list", "preferences.read"] {
        server
            .request_as(token, method, json!({}), StatusCode::FORBIDDEN)
            .await;
    }
    server
        .ok("client.revoke", json!({"clientId":grant["clientId"]}))
        .await;
    server
        .request_as(token, "thread.read", query, StatusCode::UNAUTHORIZED)
        .await;
    server.child.kill().await.unwrap();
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
    let mut server = Server::boot(&profile).await;
    let account = server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Fixture","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    let start = server
        .ok(
            "thread.start",
            json!({"accountId":account["accountId"],"prompt":"orphan"}),
        )
        .await;
    // The worker's PID is scoped to its own namespace on Linux. Observe
    // process lifetime through an open FIFO instead, without looking up PIDs.
    let lease = worker_home(&profile, &start).await.join("fixture-lease");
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
async fn a_project_client_needs_the_matching_provider_account_and_cannot_change_access() {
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
            json!({"agent":"codex","name":"Test","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    let other = server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Other","auth":"apiKey"}),
        )
        .await;
    let id = &account["accountId"];
    let start = json!({"agent":"codex","projectId":project["projectId"],
        "accountId":id,"access":"none","prompt":"hello"});
    let mut unsafe_input = start.clone();
    unsafe_input["prompt"] = json!(format!("accidentally pasted {SAMPLE}"));
    server
        .request("thread.start", unsafe_input, StatusCode::BAD_REQUEST)
        .await;
    for grant in [
        json!({"scopes":["approve"],"accountId":id}),
        json!({"scopes":["read","approve"],"accountId":id,"projectId":project["projectId"]}),
        json!({"scopes":["read","fileRead"],"accountId":id,"projectId":project["projectId"]}),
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
    let mut escalation = follow.clone();
    escalation["access"] = json!("edit");
    escalation["expectedHeadTurnId"] = receipt["turnId"].clone();
    server
        .request_as(token, "turn.start", escalation, StatusCode::FORBIDDEN)
        .await;
    let turn = server
        .request_as(token, "turn.start", follow.clone(), StatusCode::OK)
        .await;
    let resumed = server.until(&turn, "completed").await;
    assert_eq!(resumed["thread"]["access"], "none");
    assert_eq!(text(&resumed), "resumed");
    server
        .ok("client.revoke", json!({"clientId":issued[2]["clientId"]}))
        .await;
    server
        .request_as(token, "turn.start", follow, StatusCode::UNAUTHORIZED)
        .await;
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn local_login_denies_issued_clients_and_cannot_fall_back_to_a_key() {
    let root = tempdir().unwrap();
    let cwd = root.path().join("demo");
    fs::create_dir(&cwd).unwrap();
    let server = Server::isolated(&root.path().join("profile"), true).await;
    let account = server
        .ok(
            "account.save",
            json!({"name":"Personal","agent":"codex","auth":"subscription"}),
        )
        .await;
    assert_eq!(account["auth"], "subscription");
    let id = &account["accountId"];
    let select = json!({"accountId":id,"connected":true});
    // A subscription can be bound before the user has added any projects.
    assert_eq!(
        server.ok("account.bind", select.clone()).await["credentialStatus"],
        "localLogin"
    );
    let client = server
        .ok(
            "client.issue",
            json!({"accountId":id,"scopes":["read","run"]}),
        )
        .await;
    server
        .request_as(
            client["token"].as_str().unwrap(),
            "thread.start",
            json!({"accountId":id,"prompt":"hello"}),
            StatusCode::FORBIDDEN,
        )
        .await;
    let project = server
        .ok("project.register", json!({"path":cwd,"trusted":true}))
        .await;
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
    let other = server
        .ok(
            "account.save",
            json!({"name":"Other","agent":"codex","auth":"subscription"}),
        )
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
    let mut start = json!({"accountId":id,"projectId":project["projectId"],"prompt":"hello"});
    // Even formerly valid combinations must be rejected, not ignored.
    for (mode, access) in [("chat", "read"), ("project", "edit")] {
        let mut old = start.clone();
        old["agent"] = json!("codex");
        old["access"] = json!(access);
        old["subscriptionMode"] = json!(mode);
        let error = server
            .request("thread.start", old, StatusCode::BAD_REQUEST)
            .await;
        assert_eq!(error["error"]["code"], "invalid_params");
    }
    for access in ["none", "read", "edit"] {
        start["access"] = json!(access);
        server
            .request_as(token, "thread.start", start.clone(), StatusCode::FORBIDDEN)
            .await;
    }
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
    start["access"] = json!("read");
    let receipt = server.ok("thread.start", start.clone()).await;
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
    assert_eq!(result["thread"]["agent"], "codex");
    assert_eq!(result["thread"]["access"], "read");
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
    // Neither disconnecting the subscription nor explicitly selecting key
    // billing can repurpose its account ID.
    for replacement in [
        rotate,
        json!({"name":"Personal","agent":"codex","accountId":id,"auth":"apiKey"}),
    ] {
        let error = server
            .request("account.save", replacement, StatusCode::CONFLICT)
            .await;
        assert_eq!(error["error"]["code"], "account_mismatch");
    }
    let separate = server
        .ok(
            "account.save",
            json!({"name":"Metered","agent":"codex","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    assert_eq!(separate["auth"], "apiKey");
    assert_ne!(separate["accountId"], *id);
    for access in ["none", "read", "edit"] {
        start["access"] = json!(access);
        let error = server
            .request("thread.start", start.clone(), StatusCode::CONFLICT)
            .await;
        assert_eq!(error["error"]["code"], "reauth_required");
    }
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
    let mut input = json!({"agent":"claude","name":"Local","auth":"subscription"});
    let account = server.ok("account.save", input.clone()).await;
    assert_eq!(account["provider"], "anthropic");
    assert_eq!(account["auth"], "subscription");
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
