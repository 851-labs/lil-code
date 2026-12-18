//! Synthetic schedules, fresh encrypted profiles and the deterministic fake
//! agent. No OS schedulers, provider processes or external event sources.
use reqwest::{Client, StatusCode, Url, redirect::Policy};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const LIMIT: Duration = Duration::from_secs(20);
struct Server {
    child: Child,
    client: Client,
    base: String,
    owner: String,
}
impl Server {
    async fn open(path: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .args(["serve", "--profile"])
            .arg(path)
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
            .write_all(b"synthetic task profile\n")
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
        let ready: Value = serde_json::from_str(&line).unwrap();
        let base = ready["url"].as_str().unwrap().to_owned();
        assert_eq!(Url::parse(&base).unwrap().host_str(), Some("127.0.0.1"));
        Self {
            child,
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            base,
            owner: ready["token"].as_str().unwrap().to_owned(),
        }
    }
    async fn stop(mut self) {
        timeout(LIMIT, self.child.kill()).await.unwrap().unwrap();
    }
    async fn call(&self, token: &str, method: &str, params: Value) -> (StatusCode, Value) {
        let reply = self
            .client
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(token)
            .json(&params)
            .send()
            .await
            .unwrap();
        (reply.status(), reply.json().await.unwrap())
    }
    async fn ok(&self, method: &str, params: Value) -> Value {
        let (status, body) = self.call(&self.owner, method, params).await;
        assert_eq!(status, StatusCode::OK, "{method} failed: {}", body["error"]);
        body
    }
    async fn reject(&self, method: &str, params: Value, code: &str) {
        let (status, body) = self.call(&self.owner, method, params).await;
        assert!(
            status.is_client_error(),
            "{method} unexpectedly returned {status}"
        );
        assert_eq!(body["error"]["code"], code, "{method}");
    }
    async fn configure(&self, id: &str, enabled: bool) {
        self.ok("task.configure", json!({"requestId":id,"enabled":enabled}))
            .await;
    }
    async fn project(&self, path: &Path) -> Value {
        fs::create_dir(path).unwrap();
        self.ok(
            "project.register",
            json!({"requestId":"register","path":path,"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }
    async fn latest(&self, task: &Value, status: &str) -> Value {
        timeout(LIMIT, async {
            loop {
                let page = self.ok("task.runs", json!({"taskId":task})).await;
                if page["runs"][0]["status"] == status {
                    return page["runs"][0].clone();
                }
                sleep(Duration::from_millis(60)).await;
            }
        })
        .await
        .expect("task did not reach expected status")
    }
}

fn event(task: &Value, id: &str, request: &str) -> Value {
    json!({"requestId":request,"taskId":task,"eventType":"build.done","eventId":id})
}

#[tokio::test]
async fn named_events_require_opt_in_deduplicate_and_remain_cancellable_after_deletion() {
    let root = tempdir().unwrap();
    let profile = root.path().join("controller");
    let s = Server::open(&profile).await;
    assert_eq!(
        s.ok("task.list", json!({})).await,
        json!({"enabled":false,"tasks":[]})
    );
    let project = s.project(&root.path().join("demo")).await;
    let account = s
        .ok(
            "account.save",
            json!({"requestId":"account","name":"Fake","agent":"fake"}),
        )
        .await;
    let create = json!({"requestId":"new","projectId":project,"agent":"fake","accountId":account["accountId"],
        "prompt":"ask","trigger":{"kind":"event","eventType":"build.done"}});
    s.reject("task.create", create.clone(), "tasks_disabled")
        .await;
    let token = s
        .ok(
            "client.issue",
            json!({"requestId":"limited","scopes":["read","run","approve"],"projectId":project}),
        )
        .await;
    let mut count = 0;
    for method in s.ok("api.list", json!({})).await["methods"]
        .as_array()
        .unwrap()
    {
        let name = method["name"].as_str().unwrap();
        if !name.starts_with("task.") {
            continue;
        }
        count += 1;
        assert_eq!(method["grant"], "admin");
        let args = s.ok("api.describe", json!({"method":name})).await;
        assert_eq!(
            s.call(
                token["token"].as_str().unwrap(),
                name,
                args["example"].clone()
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(count, 8);
    s.configure("enable", true).await;
    let task = s.ok("task.create", create.clone()).await["taskId"].clone();
    assert_eq!(s.ok("task.create", create).await["taskId"], task);
    let mut wrong = event(&task, "job-1", "wrong");
    wrong["eventType"] = json!("other");
    s.reject("task.trigger", wrong, "invalid_params").await;
    // Concurrent deliveries carry distinct HTTP IDs but the same producer ID.
    let (a, b) = tokio::join!(
        s.ok("task.trigger", event(&task, "job-1", "first")),
        s.ok("task.trigger", event(&task, "job-1", "duplicate"))
    );
    assert_eq!(a, b);
    assert_eq!(a["runNumber"], 1);
    let waiting = s.latest(&task, "waiting").await;
    assert_eq!(waiting["eventId"], "job-1");
    let snapshot = s.ok("thread.read", json!({"threadId":a["threadId"]})).await;
    assert_eq!(snapshot["pending"][0]["scope"], "once");
    assert_eq!(snapshot["thread"]["accountId"], account["accountId"]);
    assert_eq!(snapshot["thread"]["access"], "read");
    s.reject("task.trigger", event(&task, "job-2", "busy"), "busy")
        .await;
    s.stop().await;

    let s = Server::open(&profile).await;
    let interrupted = s.latest(&task, "interrupted").await;
    s.configure("temporarily-off", false).await;
    assert_eq!(
        s.ok("task.trigger", event(&task, "job-1", "disabled-retry"))
            .await,
        a
    );
    s.reject(
        "task.trigger",
        event(&task, "job-2", "disabled-start"),
        "tasks_disabled",
    )
    .await;
    s.configure("re-enable", true).await;
    assert_eq!(interrupted["error"], "worker_lost");
    assert_eq!(
        s.ok("task.trigger", event(&task, "job-1", "redelivery"))
            .await,
        a
    );
    assert_eq!(
        s.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    s.ok(
        "task.pause",
        json!({"requestId":"pause","taskId":task,"paused":true}),
    )
    .await;
    s.reject(
        "task.trigger",
        event(&task, "job-2", "paused"),
        "task_paused",
    )
    .await;
    s.ok(
        "task.pause",
        json!({"requestId":"resume","taskId":task,"paused":false}),
    )
    .await;
    let second = s.ok("task.trigger", event(&task, "job-2", "second")).await;
    assert_eq!(second["runNumber"], 2);
    s.latest(&task, "waiting").await;
    s.reject(
        "task.cancel",
        json!({"requestId":"stale","taskId":task,"runNumber":1}),
        "stale_turn",
    )
    .await;
    s.ok("task.delete", json!({"requestId":"delete","taskId":task}))
        .await;
    s.reject(
        "task.trigger",
        event(&task, "job-3", "removed"),
        "not_found",
    )
    .await;
    s.configure("off", false).await;
    let cancel = json!({"requestId":"cancel","taskId":task,"runNumber":2});
    for _ in 0..2 {
        s.ok("task.cancel", cancel.clone()).await;
    }
    let cancelled = s.latest(&task, "cancelled").await;
    assert_eq!(cancelled["turnId"], second["turnId"]);
    let page = s.ok("task.runs", json!({"taskId":task,"limit":1})).await;
    assert_eq!(page["before"], 2);
    let older = s
        .ok("task.runs", json!({"taskId":task,"before":page["before"]}))
        .await;
    assert_eq!(older["runs"], json!([interrupted]));
    assert!(older["before"].is_null());
    assert_eq!(
        s.ok("task.list", json!({})).await,
        json!({"enabled":false,"tasks":[]})
    );
    s.stop().await;
}

#[tokio::test]
async fn one_shot_dispatch_survives_restart_and_cannot_transfer_to_a_rebound_checkout() {
    let root = tempdir().unwrap();
    let profile = root.path().join("host");
    let s = Server::open(&profile).await;
    let project = s.project(&root.path().join("demo")).await;
    s.configure("enable", true).await;
    let mut input = json!({"requestId":"timer","projectId":project,"agent":"fake","prompt":"wait","paused":true,
        "trigger":{"kind":"schedule","dueAt":1}});
    let task = s.ok("task.create", input.clone()).await["taskId"].clone();
    s.reject(
        "task.trigger",
        event(&task, "event", "wrong"),
        "invalid_params",
    )
    .await;
    s.configure("off", false).await;
    s.ok(
        "task.pause",
        json!({"requestId":"resume","taskId":task,"paused":false}),
    )
    .await;
    s.stop().await;
    let s = Server::open(&profile).await;
    sleep(Duration::from_millis(1100)).await;
    assert_eq!(
        s.ok("task.runs", json!({"taskId":task})).await["runs"],
        json!([])
    );
    s.configure("enable2", true).await;
    let run = s.latest(&task, "running").await;
    assert_eq!(run["dueAt"], 1);
    assert!(s.ok("task.list", json!({})).await["tasks"][0]["nextDueAt"].is_null());
    s.stop().await;
    let s = Server::open(&profile).await;
    s.latest(&task, "interrupted").await;
    sleep(Duration::from_millis(1100)).await;
    assert_eq!(
        s.ok("task.runs", json!({"taskId":task})).await["runs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    input["requestId"] = json!("other");
    let guarded = s.ok("task.create", input).await["taskId"].clone();
    let other = root.path().join("other");
    fs::create_dir(&other).unwrap();
    s.ok(
        "project.bind",
        json!({"requestId":"bind","projectId":project,"path":other,"trusted":true}),
    )
    .await;
    s.ok(
        "task.pause",
        json!({"requestId":"resume-other","taskId":guarded,"paused":false}),
    )
    .await;
    let blocked = s.latest(&guarded, "failed").await;
    assert_eq!(blocked["error"], "checkout_unavailable");
    assert!(blocked["turnId"].is_null() && blocked["threadId"].is_null());
    assert_eq!(
        s.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    s.stop().await;
}

#[tokio::test]
async fn malformed_schedules_and_nonportable_accounts_cannot_run() {
    let root = tempdir().unwrap();
    let s = Server::open(&root.path().join("host")).await;
    let project = s.project(&root.path().join("demo")).await;
    s.configure("enable", true).await;
    let mut input = json!({"requestId":"check","projectId":project,"agent":"fake","prompt":"wait","paused":true});
    for trigger in [
        json!({"kind":"event","eventType":""}),
        json!({"kind":"schedule","dueAt":0}),
        json!({"kind":"schedule","dueAt":1,"repeat":{"intervalSeconds":60}}),
        json!({"kind":"schedule","dueAt":1,"repeat":{"intervalSeconds":60,"maxRuns":0}}),
        json!({"kind":"schedule","dueAt":1,"repeat":{"intervalSeconds":1,"maxRuns":2}}),
        json!({"kind":"schedule","dueAt":1,"repeat":{"intervalSeconds":3600,"maxRuns":1001}}),
        json!({"kind":"schedule","dueAt":1,"eventType":"build.done"}),
    ] {
        input["trigger"] = trigger;
        s.reject("task.create", input.clone(), "invalid_params")
            .await;
    }
    input["trigger"] = json!({"kind":"schedule","dueAt":1});
    input["agent"] = json!("codex");
    s.reject("task.create", input.clone(), "invalid_params")
        .await;
    // A named provider account without a portable key cannot fall back to
    // a native session. No provider is installed or invoked by this test.
    let account = s
        .ok(
            "account.save",
            json!({"requestId":"profile","name":"Fixture","agent":"codex"}),
        )
        .await;
    input["accountId"] = account["accountId"].clone();
    s.reject("task.create", input, "reauth_required").await;
    assert_eq!(s.ok("task.list", json!({})).await["tasks"], json!([]));
    s.stop().await;
}

#[tokio::test]
async fn pairing_shares_fired_threads_but_never_enables_a_second_scheduler() {
    let root = tempdir().unwrap();
    let a = Server::open(&root.path().join("host")).await;
    let b = Server::open(&root.path().join("peer")).await;
    let path = root.path().join("checkout");
    let project = a.project(&path).await;
    a.configure("enable", true).await;
    let task = a
        .ok(
            "task.create",
            json!({"requestId":"create","projectId":project,"agent":"fake",
        "prompt":"fixture","trigger":{"kind":"event","eventType":"build.done"}}),
        )
        .await["taskId"]
        .clone();
    let invite = a.ok("device.invite", json!({"requestId":"invite"})).await;
    b.ok(
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await;
    let receipt = a.ok("task.trigger", event(&task, "one", "first")).await;
    a.latest(&task, "completed").await;
    timeout(LIMIT, async {
        loop {
            let threads = b.ok("thread.list", json!({})).await;
            if threads["threads"][0]["threadId"] == receipt["threadId"]
                && threads["threads"][0]["status"] == "completed"
            {
                break;
            }
            sleep(Duration::from_millis(75)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        b.ok("task.list", json!({})).await,
        json!({"enabled":false,"tasks":[]})
    );
    assert_eq!(
        b.ok("task.runs", json!({"taskId":task})).await["runs"],
        json!([])
    );
    b.configure("enable", true).await;
    b.reject("task.trigger", event(&task, "two", "second"), "not_found")
        .await;
    // Trust remains local and is checked for every new event.
    a.ok(
        "project.bind",
        json!({"requestId":"untrust","projectId":project,"path":path,"trusted":false}),
    )
    .await;
    a.reject("task.trigger", event(&task, "two", "again"), "untrusted")
        .await;
    b.stop().await;
    a.stop().await;
}
