//! End-to-end child delegation on disposable profiles. The only provider
//! executable used below is the repository's network-disabled scripted peer.
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const BIN: &str = env!("CARGO_BIN_EXE_lil-code");
const LIMIT: Duration = Duration::from_secs(15);

struct Server {
    child: Child,
    client: Client,
    url: String,
    token: String,
}

impl Server {
    async fn boot(profile: &Path, scripted: bool) -> Self {
        let mut cmd = Command::new(BIN);
        cmd.env_clear()
            .args(["serve", "--profile"])
            .arg(profile)
            .args(["--passphrase-stdin", "--print-token"]);
        if scripted {
            cmd.arg("--codex")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex.mjs"));
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"disposable delegation profile\n")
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
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            url,
            token: start["token"].as_str().unwrap().to_owned(),
        }
    }

    async fn post(&self, token: &str, method: &str, input: Value) -> (StatusCode, Value) {
        let res = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(&input)
            .send()
            .await
            .unwrap();
        let status = res.status();
        (status, res.json().await.unwrap())
    }
    async fn as_client(&self, token: &str, method: &str, input: Value) -> Value {
        let (status, body) = self.post(token, method, input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{method} {:?}",
            body["error"]["code"]
        );
        body
    }
    async fn ok(&self, method: &str, input: Value) -> Value {
        self.as_client(&self.token, method, input).await
    }
    async fn denied(&self, token: &str, method: &str, input: Value, error: &str) {
        let (status, body) = self.post(token, method, input).await;
        assert!(status.is_client_error(), "{method} {status}");
        assert_eq!(body["error"]["code"], error, "{method}");
    }

    async fn project(&self, root: &Path, name: &str) -> Value {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        self.ok(
            "project.register",
            json!({"requestId":name,"path":path,"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }
    async fn parent(&self, project: &Value, key: &str) -> Value {
        self.ok(
            "thread.start",
            json!({"requestId":key,"agent":"fake","projectId":project,
            "prompt":"wait","access":"edit"}),
        )
        .await
    }
    async fn snapshot(&self, receipt: &Value, status: &str) -> Value {
        timeout(LIMIT, async {
            loop {
                let (code, body) = self
                    .post(
                        &self.token,
                        "thread.read",
                        json!({"threadId":receipt["threadId"]}),
                    )
                    .await;
                assert!(matches!(code, StatusCode::OK | StatusCode::NOT_FOUND));
                if body["thread"]["status"] == status
                    && (status != "running" || body["items"][1]["text"] == "waiting")
                {
                    return body;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("thread did not reach expected state")
    }
    async fn stop(&self, receipt: &Value) {
        self.ok(
            "turn.cancel",
            json!({"requestId":uuid::Uuid::new_v4().to_string(),
            "threadId":receipt["threadId"],"turnId":receipt["turnId"]}),
        )
        .await;
    }
}

fn target(parent: &Value) -> Value {
    json!({"parentThreadId":parent["threadId"],"parentTurnId":parent["turnId"]})
}
fn launch(parent: &Value, id: &str, prompt: &str) -> Value {
    let mut request = target(parent);
    request["requestId"] = json!(id);
    request["agent"] = json!("fake");
    request["prompt"] = json!(prompt);
    request
}
fn cancel(parent: &Value, child: &Value, id: &str) -> Value {
    let mut request = target(parent);
    request["requestId"] = json!(id);
    request["threadId"] = child["threadId"].clone();
    request["turnId"] = child["turnId"].clone();
    request
}
fn outcome<'a>(snapshot: &'a Value, child: &Value) -> &'a Value {
    snapshot["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["turnId"] == child["turnId"])
        .unwrap()
}

#[tokio::test]
async fn four_children_are_bound_to_one_parent_and_cancel_together() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::boot(&tmp.path().join("state"), false).await;
    let project = s.project(tmp.path(), "demo").await;
    let parent = s.parent(&project, "parent").await;
    let initial = s.ok("subagent.list", target(&parent)).await;
    assert_eq!(initial["children"], json!([]));
    assert_eq!(initial["limit"], 4);
    let first = launch(&parent, "first", "wait");
    let (one, duplicate, two) = tokio::join!(
        s.ok("subagent.start", first.clone()),
        s.ok("subagent.start", first),
        s.ok("subagent.start", launch(&parent, "second", "ask"))
    );
    assert_eq!(one, duplicate);
    let child = s.snapshot(&one, "running").await;
    let waiting = s.snapshot(&two, "waiting").await;
    let root = s.snapshot(&parent, "running").await;
    assert_eq!(child["thread"]["access"], "read");
    assert_eq!(child["thread"]["path"], root["thread"]["path"]);
    assert_eq!(child["thread"]["projectId"], root["thread"]["projectId"]);
    assert_eq!(child["thread"]["ownerId"], root["thread"]["ownerId"]);
    let prefix = format!("a\0{}", "b".repeat(8189));
    let large = format!("{prefix}🦀");
    let (crash, large_child) = tokio::join!(
        s.ok("subagent.start", launch(&parent, "third", "crash")),
        s.ok("subagent.start", launch(&parent, "fourth", &large))
    );
    s.snapshot(&crash, "failed").await;
    s.snapshot(&large_child, "completed").await;
    s.denied(
        &s.token,
        "subagent.start",
        launch(&parent, "fifth", "extra"),
        "delegation_limit",
    )
    .await;
    s.denied(
        &s.token,
        "subagent.start",
        launch(&parent, "first", "different"),
        "request_conflict",
    )
    .await;
    s.denied(
        &s.token,
        "subagent.start",
        launch(&one, "nested", "wait"),
        "delegation_depth",
    )
    .await;
    s.denied(
        &s.token,
        "turn.start",
        json!({"requestId":"next","threadId":crash["threadId"],
        "prompt":"again"}),
        "single_turn",
    )
    .await;
    let child = s.snapshot(&crash, "failed").await;
    assert_eq!(child["thread"]["parent"], target(&parent));
    for method in ["thread.fork", "turn.retry", "thread.rewind"] {
        s.denied(&s.token,method,json!({"requestId":format!("deny-{method}"),"threadId":crash["threadId"],"turnId":crash["turnId"]}),"single_turn").await;
    }
    s.denied(&s.token,"queue.add",json!({"requestId":"queued-child","threadId":one["threadId"],"turnId":one["turnId"],"prompt":"again"}),"single_turn").await;
    let mut timed = target(&parent);
    timed["timeoutMs"] = json!(15);
    let current = s.ok("subagent.wait", timed).await;
    assert_eq!(current["complete"], false);
    assert_eq!(current["children"].as_array().unwrap().len(), 4);
    assert!(outcome(&current, &one)["result"].is_null());
    assert_eq!(outcome(&current, &two)["status"], "waiting");
    assert_eq!(outcome(&current, &crash)["error"], "worker_failed");
    assert_eq!(outcome(&current, &large_child)["result"], prefix);
    assert_eq!(outcome(&current, &large_child)["truncated"], true);
    let mut bad = cancel(&parent, &one, "mix");
    bad["turnId"] = two["turnId"].clone();
    s.denied(&s.token, "subagent.cancel", bad, "not_found")
        .await;

    let (finished, ()) = tokio::join!(s.ok("subagent.wait", target(&parent)), async {
        sleep(Duration::from_millis(60)).await;
        s.stop(&parent).await
    });
    let typed: lil_code_protocol::Subagents = serde_json::from_value(finished.clone()).unwrap();
    assert!(typed.complete);
    assert_eq!(outcome(&finished, &one)["status"], "cancelled");
    assert_eq!(outcome(&finished, &two)["status"], "cancelled");
    assert_eq!(outcome(&finished, &crash)["status"], "failed");
    assert_eq!(outcome(&finished, &large_child)["status"], "completed");
    assert_eq!(s.snapshot(&two, "cancelled").await["pending"], json!([]));
    s.denied(
        &s.token,
        "approval.respond",
        json!({"requestId":"late","threadId":two["threadId"],
        "turnId":two["turnId"],"approvalId":waiting["pending"][0]["approvalId"],
        "decision":"allowOnce"}),
        "stale_approval",
    )
    .await;
    s.snapshot(&parent, "cancelled").await;
    s.denied(
        &s.token,
        "subagent.start",
        launch(&parent, "stale", "wait"),
        "stale_turn",
    )
    .await;
}

#[tokio::test]
async fn scoped_clients_can_read_outcomes_and_stop_exactly_one_child() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::boot(&tmp.path().join("state"), false).await;
    let project = s.project(tmp.path(), "demo").await;
    let elsewhere = s.project(tmp.path(), "other").await;
    let parent = s.parent(&project, "parent").await;
    let unrelated = s.parent(&elsewhere, "other-parent").await;
    let sibling = s
        .ok(
            "thread.start",
            json!({"requestId":"another","projectId":project,"prompt":"wait"}),
        )
        .await;
    let reader = s
        .ok(
            "client.issue",
            json!({"requestId":"reader","projectId":project,"scopes":["read"]}),
        )
        .await;
    let runner = s
        .ok(
            "client.issue",
            json!({"requestId":"runner","projectId":project,"scopes":["run"]}),
        )
        .await;
    let read = reader["token"].as_str().unwrap();
    let run = runner["token"].as_str().unwrap();
    for (name, grant) in [
        ("subagent.start", "run"),
        ("subagent.cancel", "run"),
        ("subagent.list", "read"),
        ("subagent.wait", "read"),
    ] {
        let d = s.ok("api.describe", json!({"method":name})).await;
        assert_eq!(d["method"]["grant"], grant);
    }
    s.denied(
        read,
        "subagent.start",
        launch(&parent, "denied", "wait"),
        "forbidden",
    )
    .await;
    s.denied(
        run,
        "subagent.start",
        launch(&unrelated, "denied", "wait"),
        "forbidden",
    )
    .await;
    s.denied(read, "subagent.list", target(&unrelated), "forbidden")
        .await;
    s.denied(run, "subagent.list", target(&parent), "forbidden")
        .await;
    for (key, value) in [
        ("projectId", elsewhere),
        ("accountId", json!("different")),
        ("access", json!("edit")),
        ("location", json!({"kind":"local"})),
        ("model", json!("override")),
    ] {
        let mut input = launch(&parent, "invalid", "wait");
        input[key] = value;
        s.denied(run, "subagent.start", input, "invalid_params")
            .await;
    }
    let mut mismatched = launch(&parent, "agent", "wait");
    mismatched["agent"] = json!("codex");
    s.denied(run, "subagent.start", mismatched, "forbidden")
        .await;
    for ms in [0, 30001] {
        let mut input = target(&parent);
        input["timeoutMs"] = json!(ms);
        s.denied(read, "subagent.wait", input, "invalid_params")
            .await;
    }
    let first = s
        .as_client(run, "subagent.start", launch(&parent, "job", "wait"))
        .await;
    let second = s
        .as_client(run, "subagent.start", launch(&parent, "next", "wait"))
        .await;
    let other = s
        .as_client(run, "subagent.start", launch(&sibling, "unrelated", "wait"))
        .await;
    s.denied(
        read,
        "subagent.cancel",
        cancel(&parent, &first, "denied"),
        "forbidden",
    )
    .await;
    s.denied(
        run,
        "subagent.cancel",
        cancel(&sibling, &first, "wrong"),
        "not_found",
    )
    .await;
    s.denied(
        run,
        "subagent.cancel",
        cancel(&parent, &other, "wrong"),
        "not_found",
    )
    .await;
    let stop = cancel(&parent, &first, "stop-child");
    let ack = s.as_client(run, "subagent.cancel", stop.clone()).await;
    assert_eq!(s.as_client(run, "subagent.cancel", stop).await, ack);
    s.snapshot(&first, "cancelled").await;
    s.snapshot(&second, "running").await;
    s.snapshot(&parent, "running").await;
    let (response, _) = tokio::join!(s.post(read, "subagent.wait", target(&parent)), async {
        sleep(Duration::from_millis(70)).await;
        s.ok(
            "client.revoke",
            json!({"requestId":"revoke","clientId":reader["clientId"]}),
        )
        .await
    });
    assert_eq!(response.0, StatusCode::UNAUTHORIZED);
    s.stop(&parent).await;
    s.snapshot(&second, "cancelled").await;
    s.snapshot(&other, "running").await;
    s.stop(&sibling).await;
    s.stop(&unrelated).await;
}

#[tokio::test]
async fn restart_retains_results_and_interrupts_pending_work_without_relaunch() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("owner");
    let mut s = Server::boot(&profile, false).await;
    let project = s.project(tmp.path(), "demo").await;
    let parent = s.parent(&project, "parent").await;
    let pending = launch(&parent, "pending", "wait");
    let (a, b, c) = tokio::join!(
        s.ok("subagent.start", pending.clone()),
        s.ok("subagent.start", launch(&parent, "asking", "ask")),
        s.ok("subagent.start", launch(&parent, "answer", "child result"))
    );
    s.snapshot(&a, "running").await;
    s.snapshot(&b, "waiting").await;
    s.snapshot(&c, "completed").await;
    s.child.kill().await.unwrap();
    let s = Server::boot(&profile, false).await;
    s.snapshot(&parent, "interrupted").await;
    assert_eq!(s.ok("subagent.start", pending).await, a);
    // The CLI, a granted agent client and a native app read the same shape.
    let cli = Command::new(BIN)
        .env_clear()
        .env("LIL_CODE_TOKEN", &s.token)
        .env("LIL_CODE_URL", &s.url)
        .args(["api", "call", "subagent.wait", &target(&parent).to_string()])
        .output()
        .await
        .unwrap();
    assert!(cli.status.success());
    let report: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(report["complete"], true);
    assert_eq!(report["children"].as_array().unwrap().len(), 3);
    assert_eq!(outcome(&report, &a)["status"], "interrupted");
    assert_eq!(outcome(&report, &a)["error"], "worker_lost");
    assert_eq!(outcome(&report, &b)["status"], "interrupted");
    assert_eq!(outcome(&report, &c)["result"], "child result");
    assert_eq!(s.snapshot(&b, "interrupted").await["pending"], json!([]));
    let next = s
        .ok(
            "turn.start",
            json!({"requestId":"again","threadId":parent["threadId"],"prompt":"wait"}),
        )
        .await;
    s.denied(
        &s.token,
        "subagent.start",
        launch(&parent, "old-turn", "wait"),
        "stale_turn",
    )
    .await;
    let child = s
        .ok("subagent.start", launch(&next, "new-turn", "wait"))
        .await;
    s.denied(
        &s.token,
        "subagent.cancel",
        cancel(&parent, &child, "wrong-turn"),
        "not_found",
    )
    .await;
    assert_eq!(s.ok("subagent.list", target(&parent)).await, report);
    s.stop(&next).await;
    s.snapshot(&child, "cancelled").await;

    let replica = Server::boot(&tmp.path().join("replica"), false).await;
    let invite = s.ok("device.invite", json!({"requestId":"invite"})).await;
    replica
        .ok(
            "device.join",
            json!({"requestId":"join","code":invite["code"]}),
        )
        .await;
    replica.snapshot(&c, "completed").await;
    replica
        .denied(
            &replica.token,
            "subagent.list",
            target(&parent),
            "wrong_owner",
        )
        .await;
    replica
        .denied(
            &replica.token,
            "subagent.start",
            launch(&next, "remote", "wait"),
            "wrong_owner",
        )
        .await;
}

#[tokio::test]
async fn named_provider_delegation_checks_the_callers_account_and_starts_fresh() {
    let node = ["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file());
    let sandbox = if cfg!(target_os = "macos") {
        Path::new("/usr/bin/sandbox-exec").is_file()
    } else {
        ["/usr/bin/bwrap", "/bin/bwrap"]
            .iter()
            .any(|p| Path::new(p).is_file())
    };
    if !node || !sandbox {
        eprintln!(
            "Skipping local scripted provider check. Requires Node and sandbox-exec or Bubblewrap."
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::boot(&tmp.path().join("state"), true).await;
    let project = s.project(tmp.path(), "demo").await;
    let setup = |id: &str| json!({"requestId":id,"agent":"codex","name":id,"credential":"synthetic-delegation-value"});
    let account = s.ok("account.save", setup("one")).await;
    let different = s.ok("account.save", setup("two")).await;
    let parent = s
        .ok(
            "thread.start",
            json!({"requestId":"parent","projectId":project,"agent":"codex",
        "accountId":account["accountId"],"model":"demo","prompt":"wait","access":"edit"}),
        )
        .await;
    s.snapshot(&parent, "running").await;
    let mut request = launch(&parent, "child", "resume-check");
    request["agent"] = json!("codex");
    for id in [Value::Null, different["accountId"].clone()] {
        let grant = s
            .ok(
                "client.issue",
                json!({"requestId":uuid::Uuid::new_v4().to_string(),
            "scopes":["run"],"projectId":project,"accountId":id}),
            )
            .await;
        s.denied(
            grant["token"].as_str().unwrap(),
            "subagent.start",
            request.clone(),
            "forbidden",
        )
        .await;
    }
    assert_eq!(
        s.ok("subagent.list", target(&parent)).await["children"],
        json!([])
    );
    let grant = s
        .ok(
            "client.issue",
            json!({"requestId":"grant","scopes":["read","run"],
        "projectId":project,"accountId":account["accountId"]}),
        )
        .await;
    let token = grant["token"].as_str().unwrap();
    let child = s.as_client(token, "subagent.start", request.clone()).await;
    let report = s.as_client(token, "subagent.wait", target(&parent)).await;
    assert_eq!(outcome(&report, &child)["result"], "fresh");
    let snapshot = s.snapshot(&child, "completed").await;
    assert_eq!(snapshot["thread"]["accountId"], account["accountId"]);
    assert_eq!(snapshot["thread"]["model"], "demo");
    assert_eq!(snapshot["thread"]["access"], "read");
    s.ok(
        "account.remove",
        json!({"requestId":"remove","accountId":account["accountId"]}),
    )
    .await;
    request["requestId"] = json!("removed");
    s.denied(token, "subagent.start", request, "not_found")
        .await;
    s.stop(&parent).await;
    s.snapshot(&parent, "cancelled").await;
}
