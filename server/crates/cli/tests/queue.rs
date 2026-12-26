//! Queue and steering through the public API. Each test has its own encrypted
//! profile. Only the scripted stdio peers may run and network stays disabled.
#[path = "support/agents.rs"]
mod agents;
mod support;
use support::Server;

use serde_json::{Value, json};
use std::{fs, path::Path, time::Duration};
use tokio::time::{sleep, timeout};

const LIMIT: Duration = Duration::from_secs(15);
const SAMPLE: &str = "local-synthetic-test-key";

impl Server {
    async fn boot(root: &Path) -> Self {
        let mut cmd = Self::command(&root.join("profile"));
        cmd.args(["--port", "0"])
            .arg("--codex")
            .arg(agents::fixture("codex.mjs"))
            .arg("--opencode")
            .arg(agents::fixture("opencode.mjs"));
        Self::spawn(cmd, "private demo queue profile", LIMIT).await
    }

    async fn call(
        &self,
        token: &str,
        method: &str,
        mut params: Value,
        error: Option<&str>,
    ) -> Value {
        if !matches!(method, "queue.list" | "thread.read") && params.get("requestId").is_none() {
            params["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        }
        let reply = self.send(token, method, &params).await;
        let status = reply.status();
        let raw = reply.text().await.unwrap();
        for marker in [
            SAMPLE,
            "native-turn",
            "sample-codex-thread",
            "private provider error",
        ] {
            assert!(!raw.contains(marker), "{method} exposed private data");
        }
        let json: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            status.is_success(),
            error.is_none(),
            "{method}: {status} {:?}",
            json["error"]["code"]
        );
        assert_eq!(json["error"]["code"].as_str(), error, "{method}");
        json
    }

    async fn ok(&self, method: &str, body: Value) -> Value {
        self.call(&self.owner, method, body, None).await
    }

    async fn fails(&self, method: &str, body: Value, code: &str) {
        self.call(&self.owner, method, body, Some(code)).await;
    }

    async fn project(&self, path: &Path) -> Value {
        fs::create_dir(path).unwrap();
        self.ok(
            "project.register",
            json!({"path":path.canonicalize().unwrap(),"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }

    async fn start(
        &self,
        project: &Value,
        agent: &str,
        account: Option<&Value>,
        access: &str,
    ) -> Value {
        let thread = self
            .ok(
                "thread.start",
                json!({"projectId":project,"agent":agent,"prompt":"wait","accountId":account,
                "model":"openai/test","access":access}),
            )
            .await;
        self.wait("thread.read", &thread, |s| {
            s["entries"][1]["text"] == "waiting"
        })
        .await;
        thread
    }

    async fn wait(&self, method: &str, r: &Value, done: impl Fn(&Value) -> bool) -> Value {
        let query = json!({"threadId":r["threadId"]});
        timeout(LIMIT, async {
            loop {
                let snapshot = self.ok(method, query.clone()).await;
                if done(&snapshot) {
                    return snapshot;
                }
                sleep(Duration::from_millis(12)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{method} did not reach the expected state"))
    }

    async fn queue(&self, r: &Value) -> Value {
        self.ok("queue.list", json!({"threadId":r["threadId"]}))
            .await
    }

    async fn add(&self, r: &Value, prompt: &str) -> Value {
        self.ok("queue.add", message(r, prompt)).await
    }
}

fn message(r: &Value, prompt: &str) -> Value {
    json!({"threadId":r["threadId"],"turnId":r["turnId"],"prompt":prompt})
}

fn resume(r: &Value, q: &Value) -> Value {
    json!({"threadId":r["threadId"],"turnId":r["turnId"],"queueId":q["queueId"]})
}

fn users(s: &Value) -> Vec<&str> {
    s["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["role"] == "user")
        .map(|v| v["text"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn folderless_steering_and_queue_keep_no_access_and_reject_project_clients() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("other")).await;
    let restricted = s
        .ok(
            "client.issue",
            json!({"projectId":project,"scopes":["read","run"]}),
        )
        .await;
    let token = restricted["token"].as_str().unwrap();
    let t = s
        .ok("thread.start", json!({"agent":"fake","prompt":"wait"}))
        .await;
    s.wait("thread.read", &t, |v| v["entries"][1]["text"] == "waiting")
        .await;
    for method in ["queue.add", "turn.steer"] {
        s.call(token, method, message(&t, "wrong scope"), Some("forbidden"))
            .await;
        let mut escalation = message(&t, "unexpected");
        escalation["access"] = json!("edit");
        s.fails(method, escalation, "invalid_params").await;
    }
    s.call(
        token,
        "queue.list",
        json!({"threadId":t["threadId"]}),
        Some("forbidden"),
    )
    .await;
    s.add(&t, "next").await;
    s.ok("turn.steer", message(&t, "finish")).await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][1]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["wait", "finish", "next"]);
    assert!(done["thread"]["projectId"].is_null());
    assert!(done["thread"]["path"].is_null());
    for turn in done["turns"].as_array().unwrap() {
        assert_eq!(turn["access"], "none");
    }
}

#[tokio::test]
async fn durable_order_edit_move_remove_and_steer_without_a_second_live_turn() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let t = s.start(&project, "fake", None, "read").await;
    let mut add = message(&t, "second");
    add["requestId"] = json!("once");
    let a = s.ok("queue.add", add.clone()).await;
    assert_eq!(a, s.ok("queue.add", add.clone()).await);
    add["prompt"] = json!("bad retry");
    s.fails("queue.add", add, "request_conflict").await;
    let b = s.add(&t, "before edit").await;
    let c = s.add(&t, "removed").await;
    let mut update = b.clone();
    update["position"] = json!(0);
    s.fails("queue.update", update.clone(), "invalid_params")
        .await;
    update["position"] = json!(1);
    update["prompt"] = json!("first");
    s.ok("queue.update", update).await;
    s.ok("queue.remove", c).await;
    let q = s.queue(&t).await;
    assert_eq!(
        q["items"],
        json!([
            {"queueId":b["queueId"],"position":1,"prompt":"first"},
            {"queueId":a["queueId"],"position":2,"prompt":"second"}
        ])
    );
    s.fails(
        "turn.start",
        json!({"threadId":t["threadId"],"prompt":"bypass"}),
        "busy",
    )
    .await;
    let mut wrong = message(&t, "late");
    wrong["turnId"] = json!("stale");
    s.fails("turn.steer", wrong.clone(), "stale_turn").await;
    s.fails("queue.add", wrong, "stale_turn").await;
    let mut steer = message(&t, "course correction");
    steer["requestId"] = json!("steer");
    let accepted = s.ok("turn.steer", steer.clone()).await;
    assert_eq!(s.ok("turn.steer", steer).await, accepted);
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][2]["status"] == "completed"
        })
        .await;
    assert_eq!(
        users(&done),
        ["wait", "course correction", "first", "second"]
    );
    assert_eq!(done["entries"][2]["entryId"], accepted["steerId"]);
    assert_eq!(done["entries"][2]["turnId"], t["turnId"]);
    assert_eq!(done["entries"][3]["role"], "assistant");
    assert_eq!(done["turns"][1]["turnId"], b["queueId"]);
    assert_eq!(done["turns"][2]["turnId"], a["queueId"]);
    let q = s.queue(&t).await;
    assert_eq!(q["steering"]["status"], "applied");
    assert_eq!(q["items"], json!([]));
    s.fails("queue.add", message(&t, "stale"), "stale_turn")
        .await;
    s.fails("queue.remove", a, "not_found").await;
}

#[tokio::test]
async fn cancellation_and_process_loss_preserve_pending_work_without_replay() {
    let root = tempfile::tempdir().unwrap();
    let mut s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let t = s.start(&project, "fake", None, "read").await;
    let head = s.add(&t, "wait").await;
    let mut add = message(&t, "remaining private prompt");
    add["requestId"] = json!("durable");
    let tail = s.ok("queue.add", add.clone()).await;
    s.ok("turn.cancel", t.clone()).await;
    s.wait("queue.list", &t, |v| v["pausedReason"] == "cancelled")
        .await;
    s.fails("turn.steer", message(&t, "late"), "stale_turn")
        .await;
    s.fails("thread.rewind", t.clone(), "queue_paused").await;
    s.fails("queue.resume", resume(&t, &tail), "stale_queue")
        .await;
    s.fails(
        "turn.start",
        json!({"threadId":t["threadId"],"prompt":"skip"}),
        "queue_paused",
    )
    .await;
    let mut request = resume(&t, &head);
    request["requestId"] = json!("resume");
    let restarted = s.ok("queue.resume", request.clone()).await;
    assert_eq!(restarted["turnId"], head["queueId"]);
    s.wait("thread.read", &t, |v| {
        v["entries"]
            .as_array()
            .unwrap()
            .last()
            .is_some_and(|i| i["turnId"] == head["queueId"] && i["text"] == "waiting")
    })
    .await;
    s.child.kill().await.unwrap();
    for sidecar in ["state.sqlite", "state.sqlite-wal"] {
        if let Ok(raw) = fs::read(root.path().join("profile").join(sidecar)) {
            assert!(!String::from_utf8_lossy(&raw).contains("remaining private prompt"));
        }
    }
    let s = Server::boot(root.path()).await;
    assert_eq!(s.ok("queue.resume", request).await, restarted);
    assert_eq!(s.ok("queue.add", add).await, tail);
    let q = s.queue(&t).await;
    assert_eq!(q["pausedReason"], "interrupted");
    assert_eq!(q["items"].as_array().unwrap().len(), 1);
    assert_eq!(q["items"][0]["queueId"], tail["queueId"]);
    s.fails("queue.resume", resume(&t, &tail), "stale_turn")
        .await;
    let resumed = s.ok("queue.resume", resume(&restarted, &tail)).await;
    let done = s
        .wait("thread.read", &resumed, |v| {
            v["thread"]["status"] == "completed"
        })
        .await;
    assert_eq!(done["turns"][0]["status"], "cancelled");
    assert_eq!(done["turns"][1]["status"], "interrupted");
    assert_eq!(users(&done), ["wait", "wait", "remaining private prompt"]);
}

#[tokio::test]
async fn revalidate_original_account_grant_and_checkout_before_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let folder = root.path().join("project");
    let project = s.project(&folder).await;
    let other = s.project(&root.path().join("elsewhere")).await;
    let account = s
        .ok("account.save", json!({"agent":"fake","name":"demo"}))
        .await;
    let id = &account["accountId"];
    let t = s.start(&project, "fake", Some(id), "read").await;
    for grant in [
        json!({"projectId":project,"scopes":["read"]}),
        json!({"projectId":project,"scopes":["run","read"]}),
        json!({"projectId":other,"scopes":["run","read"],"accountId":id}),
    ] {
        let restricted = s.ok("client.issue", grant).await;
        let token = restricted["token"].as_str().unwrap();
        for method in ["queue.add", "turn.steer"] {
            s.call(token, method, message(&t, "untrusted"), Some("forbidden"))
                .await;
        }
        s.call(
            token,
            "queue.list",
            json!({"threadId":t["threadId"]}),
            Some("forbidden"),
        )
        .await;
    }
    let grant = json!({"projectId":project,"scopes":["run","read"],"accountId":id});
    let author = s.ok("client.issue", grant.clone()).await;
    let second = s.ok("client.issue", grant).await;
    let head = s
        .call(
            author["token"].as_str().unwrap(),
            "queue.add",
            message(&t, "revoked"),
            None,
        )
        .await;
    let tail = s.add(&t, "safe follow-up").await;
    let mut edit = head.clone();
    edit["prompt"] = json!("unauthorized edit");
    s.call(
        second["token"].as_str().unwrap(),
        "queue.update",
        edit,
        Some("forbidden"),
    )
    .await;
    s.ok("client.revoke", json!({"clientId":author["clientId"]}))
        .await;
    s.ok("turn.steer", message(&t, "finish")).await;
    let q = s
        .wait("queue.list", &t, |v| v["pausedReason"] == "forbidden")
        .await;
    assert_eq!(q["items"].as_array().unwrap().len(), 2);
    s.fails("queue.resume", resume(&t, &head), "forbidden")
        .await;
    s.ok("queue.remove", head).await;
    for trusted in [false, true] {
        s.ok(
            "project.bind",
            json!({"projectId":project,"trusted":trusted,"path":folder.canonicalize().unwrap()}),
        )
        .await;
        if !trusted {
            s.fails("queue.resume", resume(&t, &tail), "untrusted")
                .await;
            assert_eq!(s.queue(&t).await["items"][0]["queueId"], tail["queueId"]);
        }
    }
    s.ok("queue.resume", resume(&t, &tail)).await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][1]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["wait", "finish", "safe follow-up"]);
}

#[tokio::test]
async fn owner_edits_cannot_attach_files_the_queued_author_cannot_use() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let client = s
        .ok(
            "client.issue",
            json!({"projectId":project,"scopes":["run"]}),
        )
        .await;
    let runner = client["token"].as_str().unwrap();
    let t = s
        .ok(
            "thread.start",
            json!({"projectId":project,"agent":"fake","prompt":"ask"}),
        )
        .await;
    let waiting = s
        .wait("thread.read", &t, |v| v["thread"]["status"] == "waiting")
        .await;
    let queued = s
        .call(runner, "queue.add", message(&t, "original"), None)
        .await;
    let before = s.queue(&t).await;
    let upload = |name: &str| {
        json!({
            "projectId": project, "name": name, "mediaType": "text/plain", "dataBase64": "dGVzdA=="
        })
    };
    let owner_file = s.ok("attachment.upload", upload("owner.txt")).await;
    let mut edit = json!({
        "threadId":t["threadId"],"queueId":queued["queueId"],"requestId":"edit-files",
        "prompt":"updated", "attachmentIds":[owner_file["attachmentId"]]
    });
    s.fails("queue.update", edit.clone(), "forbidden").await;
    assert_eq!(s.queue(&t).await, before);

    // A rejected edit reserves no receipt. The owner can select a file the
    // original author uploaded, and a replay after dispatch is harmless.
    let allowed = s
        .call(runner, "attachment.upload", upload("runner.txt"), None)
        .await;
    edit["attachmentIds"] = json!([allowed["attachmentId"]]);
    let ack = s.ok("queue.update", edit.clone()).await;
    s.ok(
        "approval.respond",
        json!({
            "threadId":t["threadId"],"turnId":t["turnId"],
            "approvalId":waiting["pending"][0]["approvalId"],"decision":"deny"
        }),
    )
    .await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][1]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["ask", "updated"]);
    assert!(
        done["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["turnId"] == queued["queueId"]
                && item["attachments"] == json!([allowed]))
    );
    assert_eq!(s.ok("queue.update", edit).await, ack);
    assert_eq!(s.queue(&t).await["items"], json!([]));
}

#[tokio::test]
async fn waiting_for_approval_allows_queueing_and_failure_stops_dispatch() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let t = s
        .ok(
            "thread.start",
            json!({"projectId":project,"agent":"fake","prompt":"ask"}),
        )
        .await;
    let before = s
        .wait("thread.read", &t, |v| v["thread"]["status"] == "waiting")
        .await;
    s.fails("turn.steer", message(&t, "late"), "stale_turn")
        .await;
    let first = s.add(&t, "crash").await;
    let tail = s.add(&t, "next").await;
    s.ok(
        "approval.respond",
        json!({
            "threadId":t["threadId"], "turnId":t["turnId"],
            "approvalId":before["pending"][0]["approvalId"],"decision":"deny"
        }),
    )
    .await;
    let q = s
        .wait("queue.list", &t, |v| v["pausedReason"] == "failed")
        .await;
    assert_eq!(q["turnId"], first["queueId"]);
    assert_eq!(q["items"][0]["queueId"], tail["queueId"]);
    s.ok("queue.resume", resume(&q, &tail)).await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][2]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["ask", "crash", "next"]);
}

fn scripted_peers() -> bool {
    let sandbox = if cfg!(target_os = "macos") {
        Path::new("/usr/bin/sandbox-exec").is_file()
    } else {
        cfg!(target_os = "linux")
            && ["/usr/bin/bwrap", "/bin/bwrap"]
                .iter()
                .any(|p| Path::new(p).is_file())
    };
    let node = ["/opt/homebrew/bin/node", "/usr/bin/node", "/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file());
    if !sandbox || !node {
        eprintln!("Skipping scripted peer test. Requires Node and sandbox-exec or Bubblewrap.");
    }
    sandbox && node
}

async fn provider(s: &Server, project: &Value, agent: &str) -> Value {
    let account = s
        .ok(
            "account.save",
            json!({"name":uuid::Uuid::new_v4().to_string(),"agent":agent,"auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    s.start(project, agent, Some(&account["accountId"]), "none")
        .await
}

#[tokio::test]
async fn scoped_clients_cannot_steer_or_queue_beyond_their_file_permissions() {
    if !scripted_peers() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let account = s
        .ok(
            "account.save",
            json!({"name":"demo","agent":"codex","auth":"apiKey","credential":SAMPLE}),
        )
        .await;
    let id = &account["accountId"];
    let t = s.start(&project, "codex", Some(id), "edit").await;
    for scopes in [
        json!(["run"]),
        json!(["run", "fileRead"]),
        json!(["run", "fileWrite"]),
    ] {
        let client = s
            .ok(
                "client.issue",
                json!({"projectId":project,"accountId":id,"scopes":scopes}),
            )
            .await;
        for method in ["turn.steer", "queue.add"] {
            s.call(
                client["token"].as_str().unwrap(),
                method,
                message(&t, "wrong scope"),
                Some("forbidden"),
            )
            .await;
        }
    }
    let author = s
        .ok(
            "client.issue",
            json!({"projectId":project,"accountId":id,"scopes":["run","fileRead","fileWrite"]}),
        )
        .await;
    let head = s
        .call(
            author["token"].as_str().unwrap(),
            "queue.add",
            message(&t, "withdrawn"),
            None,
        )
        .await;
    s.ok("client.revoke", json!({"clientId":author["clientId"]}))
        .await;
    s.ok("turn.steer", message(&t, "finish")).await;
    let queue = s
        .wait("queue.list", &t, |v| v["pausedReason"] == "forbidden")
        .await;
    assert_eq!(queue["items"][0]["queueId"], head["queueId"]);
    s.fails("queue.resume", resume(&t, &head), "forbidden")
        .await;
}

#[tokio::test]
async fn native_steering_requires_matching_request_and_turn_without_a_fallback() {
    if !scripted_peers() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let t = provider(&s, &project, "codex").await;
    for method in ["queue.add", "turn.steer"] {
        s.fails(method, message(&t, SAMPLE), "invalid_params").await;
    }
    let tail = s.add(&t, "resume-check").await;
    let mut edit = tail.clone();
    edit["prompt"] = json!(SAMPLE);
    s.fails("queue.update", edit, "invalid_params").await;
    s.ok("turn.steer", message(&t, "reject")).await;
    s.wait("queue.list", &t, |v| v["steering"]["status"] == "rejected")
        .await;
    let steer = s.ok("turn.steer", message(&t, "new direction")).await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][1]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["wait", "new direction", "resume-check"]);
    assert_eq!(done["entries"][2]["entryId"], steer["steerId"]);
    assert_eq!(done["entries"][3]["text"], "new direction");
    assert_eq!(done["entries"][5]["text"], "resumed");
    assert_eq!(done["turns"][1]["turnId"], tail["queueId"]);
    for prompt in ["wrong-turn", "wrong-thread", "wrong-request"] {
        let t = provider(&s, &project, "codex").await;
        s.ok("turn.steer", message(&t, prompt)).await;
        let failed = s
            .wait("thread.read", &t, |v| v["thread"]["status"] == "failed")
            .await;
        assert_eq!(users(&failed), ["wait"]);
        assert_eq!(s.queue(&t).await["steering"]["status"], "interrupted");
    }
    let other = provider(&s, &project, "opencode").await;
    s.fails("turn.steer", message(&other, "ignore"), "steer_unsupported")
        .await;
    assert_eq!(s.queue(&other).await["items"], json!([]));
    s.ok("turn.cancel", other.clone()).await;
    s.wait("thread.read", &other, |v| {
        v["thread"]["status"] == "cancelled"
    })
    .await;
}

#[tokio::test]
async fn unacknowledged_native_input_cannot_cross_a_restart_or_displace_the_queue() {
    if !scripted_peers() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let mut s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let t = provider(&s, &project, "codex").await;
    let q = s.add(&t, "resume-check").await;
    let mut request = message(&t, "no-ack");
    request["requestId"] = json!("ambiguous");
    let receipt = s.ok("turn.steer", request.clone()).await;
    s.wait("queue.list", &t, |v| v["steering"]["status"] == "sending")
        .await;
    s.fails("turn.steer", message(&t, "overtake"), "busy").await;
    s.child.kill().await.unwrap();
    let s = Server::boot(root.path()).await;
    assert_eq!(s.ok("turn.steer", request).await, receipt);
    let view = s.queue(&t).await;
    assert_eq!(view["steering"]["status"], "interrupted");
    assert_eq!(view["pausedReason"], "interrupted");
    s.ok("queue.resume", resume(&t, &q)).await;
    let done = s
        .wait("thread.read", &t, |v| {
            v["turns"][1]["status"] == "completed"
        })
        .await;
    assert_eq!(users(&done), ["wait", "resume-check"]);
}

#[tokio::test]
async fn queued_account_removal_blocks_execution_without_losing_the_prompt() {
    let root = tempfile::tempdir().unwrap();
    let s = Server::boot(root.path()).await;
    let project = s.project(&root.path().join("project")).await;
    let account = s
        .ok("account.save", json!({"agent":"fake","name":"temporary"}))
        .await;
    let t = s
        .ok(
            "thread.start",
            json!({"projectId":project, "agent":"fake",
        "accountId":account["accountId"], "prompt":"ask"}),
        )
        .await;
    let before = s
        .wait("thread.read", &t, |v| v["thread"]["status"] == "waiting")
        .await;
    let q = s.add(&t, "never dispatched").await;
    s.ok("account.remove", json!({"accountId":account["accountId"]}))
        .await;
    s.ok(
        "approval.respond",
        json!({
            "threadId":t["threadId"],"turnId":t["turnId"],
            "approvalId":before["pending"][0]["approvalId"],"decision":"deny"
        }),
    )
    .await;
    let view = s
        .wait("queue.list", &t, |v| v["pausedReason"] == "not_found")
        .await;
    assert_eq!(view["items"][0]["queueId"], q["queueId"]);
    s.fails("queue.resume", resume(&t, &q), "not_found").await;
    s.ok("queue.remove", q).await;
    let done = s.ok("thread.read", json!({"threadId":t["threadId"]})).await;
    assert_eq!(users(&done), ["ask"]);
}
