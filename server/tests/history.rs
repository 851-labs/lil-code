//! Public HTTP conformance on isolated loopback profiles. The only optional
//! provider is the checked-in scripted peer with network access disabled.
use reqwest::{Client, StatusCode, redirect::Policy};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::{sleep, timeout},
};

const METHODS: [&str; 3] = ["turn.retry", "thread.fork", "thread.rewind"];
const LIMIT: Duration = Duration::from_secs(20);

struct Server {
    child: Child,
    client: Client,
    base: String,
    token: String,
}

impl Server {
    async fn start(profile: &Path, scripted: bool) -> Self {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_lil-code"));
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
            .write_all(b"disposable history test profile\n")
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
            client: Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
            base,
            token: startup["token"].as_str().unwrap().to_owned(),
        }
    }

    async fn call(&self, token: &str, method: &str, input: &Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.base))
            .bearer_auth(token)
            .json(input)
            .send()
            .await
            .unwrap();
        let status = response.status();
        (status, response.json().await.unwrap())
    }

    async fn ok(&self, method: &str, input: Value) -> Value {
        let (status, body) = self.call(&self.token, method, &input).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{method} {:?}",
            body["error"]["code"]
        );
        body
    }

    async fn denied(&self, token: &str, method: &str, input: Value, code: &str) {
        let (status, body) = self.call(token, method, &input).await;
        assert!(status.is_client_error(), "{method} {status}");
        assert_eq!(body["error"]["code"], code, "{method}");
    }

    async fn until(&self, thread: &Value, ready: impl Fn(&Value) -> bool) -> Value {
        let query = json!({"threadId":thread["threadId"],"limit":100});
        timeout(LIMIT, async {
            loop {
                let (status, body) = self.call(&self.token, "thread.read", &query).await;
                assert!(matches!(status, StatusCode::OK | StatusCode::NOT_FOUND));
                if status == StatusCode::OK && ready(&body) {
                    return body;
                }
                sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("history did not arrive")
    }

    async fn status(&self, thread: &Value, expected: &str) -> Value {
        self.until(thread, |s| s["thread"]["status"] == expected)
            .await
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

    async fn next(&self, thread: &Value, prompt: &str) -> Value {
        self.ok(
            "turn.start",
            json!({"requestId":uuid::Uuid::new_v4().to_string(),
            "threadId":thread["threadId"],"prompt":prompt}),
        )
        .await
    }
}

fn point(source: &Value, request: &str) -> Value {
    json!({"requestId":request,"threadId":source["threadId"],"turnId":source["turnId"]})
}
fn contents(s: &Value) -> Vec<(&str, &str)> {
    s["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| (i["role"].as_str().unwrap(), i["text"].as_str().unwrap()))
        .collect()
}

#[tokio::test]
async fn branches_preserve_history_and_replicate_without_replaying_work() {
    let tmp = tempfile::tempdir().unwrap();
    let profile = tmp.path().join("owner");
    let mut s = Server::start(&profile, false).await;
    let project = s.project(tmp.path(), "project").await;
    let first = s
        .ok(
            "thread.start",
            json!({"requestId":"first","agent":"fake","projectId":project,
        "prompt":"ask","access":"edit"}),
        )
        .await;
    let pending = s.status(&first, "waiting").await;
    let approval = &pending["pending"][0]["approvalId"];
    for method in METHODS {
        s.denied(&s.token, method, point(&first, method), "busy")
            .await;
    }
    s.ok(
        "approval.respond",
        json!({"requestId":"yes","threadId":first["threadId"],
        "turnId":first["turnId"],"approvalId":approval,"decision":"allowOnce"}),
    )
    .await;
    let original = s.status(&first, "completed").await;
    let second = s.next(&first, "second").await;
    let two = s.status(&second, "completed").await;
    let last = s.next(&first, "later").await;
    let all = s.status(&last, "completed").await;
    let sentinel = tmp.path().join("project/keep");
    fs::write(&sentinel, "newer file contents").unwrap();

    let fork = s.ok("thread.fork", point(&second, "fork")).await;
    assert_ne!(fork["threadId"], first["threadId"]);
    assert_ne!(fork["turnId"], second["turnId"]);
    assert_eq!(
        fork["origin"],
        json!({"operation":"fork","sourceThreadId":first["threadId"],
        "sourceTurnId":second["turnId"],"inheritedTurns":2,"providerContext":"fresh","filesRestored":false})
    );
    let branch = s.status(&fork, "completed").await;
    assert_eq!(branch["thread"]["origin"], fork["origin"]);
    assert_eq!(contents(&branch), contents(&two));
    assert_eq!(branch["pending"], json!([]));
    assert_eq!(branch["thread"]["path"], two["thread"]["path"]);
    for item in branch["items"].as_array().unwrap() {
        assert_eq!(item["threadId"], fork["threadId"]);
        assert!(
            all["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["itemId"] != item["itemId"])
        );
    }
    let review = s
        .ok("changes.diff", json!({"threadId":fork["threadId"]}))
        .await;
    assert_eq!(review["turnId"], fork["turnId"]);
    assert_eq!(review["threadId"], fork["threadId"]);
    s.denied(
        &s.token,
        "changes.diff",
        json!({"threadId":fork["threadId"],"turnId":second["turnId"]}),
        "not_found",
    )
    .await;

    let retry_input = point(&second, "retry");
    let (retry, duplicate) = tokio::join!(
        s.ok("turn.retry", retry_input.clone()),
        s.ok("turn.retry", retry_input.clone())
    );
    assert_eq!(retry, duplicate);
    let retried = s.status(&retry, "completed").await;
    assert_eq!(retry["origin"]["inheritedTurns"], 1);
    assert_eq!(contents(&retried), contents(&two));
    assert_eq!(retried["turns"][1]["turnId"], retry["turnId"]);
    assert_eq!(retried["turns"][1]["number"], 2);
    s.denied(
        &s.token,
        "turn.retry",
        point(&last, "retry"),
        "request_conflict",
    )
    .await;
    let mut rewind = point(&first, "rewind");
    rewind["expectedHeadTurnId"] = first["turnId"].clone();
    s.denied(&s.token, "thread.rewind", rewind.clone(), "stale_turn")
        .await;
    rewind["expectedHeadTurnId"] = last["turnId"].clone();
    let rewound = s.ok("thread.rewind", rewind.clone()).await;
    assert_eq!(s.ok("thread.rewind", rewind).await, rewound);
    assert_eq!(
        contents(&s.status(&rewound, "completed").await),
        contents(&original)
    );
    assert_eq!(
        fs::read_to_string(&sentinel).unwrap(),
        "newer file contents"
    );
    let archived = s.status(&first, "completed").await;
    assert_eq!(archived["thread"]["archived"], true);
    assert_eq!(archived["turns"], all["turns"]);
    assert_eq!(archived["items"], all["items"]);
    let listed = s.ok("thread.list", json!({})).await;
    assert_eq!(listed["threads"].as_array().unwrap().len(), 3);

    let replica = Server::start(&tmp.path().join("replica"), false).await;
    let invite = s.ok("device.invite", json!({"requestId":"invite"})).await;
    replica
        .ok(
            "device.join",
            json!({"requestId":"join","code":invite["code"]}),
        )
        .await;
    let remote = replica
        .until(&fork, |r| r["items"] == branch["items"])
        .await;
    assert_eq!(remote["thread"]["origin"], fork["origin"]);
    assert!(remote["thread"]["path"].is_null());
    assert_eq!(
        replica
            .ok("changes.diff", json!({"threadId":fork["threadId"]}))
            .await,
        review
    );
    replica
        .until(&last, |r| r["thread"]["archived"] == true)
        .await;
    replica
        .until(&retry, |r| r["items"] == retried["items"])
        .await;
    replica
        .until(&rewound, |r| r["thread"]["origin"] == rewound["origin"])
        .await;
    for method in METHODS {
        replica
            .denied(&replica.token, method, point(&fork, method), "wrong_owner")
            .await;
    }

    s.child.kill().await.unwrap();
    let s = Server::start(&profile, false).await;
    assert_eq!(s.ok("turn.retry", retry_input).await, retry);
    assert_eq!(
        s.ok("thread.list", json!({})).await["threads"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let ask = s.ok("turn.retry", point(&first, "again")).await;
    let waiting = s.status(&ask, "waiting").await;
    assert_eq!(contents(&waiting), vec![("user", "ask")]);
    assert_ne!(waiting["pending"][0]["approvalId"], *approval);
    s.denied(
        &s.token,
        "approval.respond",
        json!({"requestId":"old-approval","threadId":ask["threadId"],
        "turnId":ask["turnId"],"approvalId":approval,"decision":"allowOnce"}),
        "stale_approval",
    )
    .await;
    s.denied(
        &s.token,
        "turn.cancel",
        json!({"requestId":"wrong","threadId":ask["threadId"],
        "turnId":first["turnId"]}),
        "stale_turn",
    )
    .await;
    s.ok("turn.cancel", point(&ask, "stop")).await;
    s.status(&ask, "cancelled").await;
}

#[tokio::test]
async fn project_turn_binding_and_writer_checks_apply_to_branches() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::start(&tmp.path().join("state"), false).await;
    let a = s.project(tmp.path(), "a").await;
    let b = s.project(tmp.path(), "b").await;
    let source = s
        .ok(
            "thread.start",
            json!({"requestId":"start","projectId":a,
        "prompt":"original","agent":"fake","access":"edit"}),
        )
        .await;
    let other = s
        .ok(
            "thread.start",
            json!({"requestId":"other","projectId":b,"prompt":"other"}),
        )
        .await;
    s.status(&source, "completed").await;
    s.status(&other, "completed").await;
    let reader = s
        .ok(
            "client.issue",
            json!({"requestId":"reader","projectId":a,"scopes":["read"]}),
        )
        .await;
    let runner = s
        .ok(
            "client.issue",
            json!({"requestId":"runner","projectId":a,"scopes":["run"]}),
        )
        .await;
    let reader = reader["token"].as_str().unwrap();
    let runner = runner["token"].as_str().unwrap();
    for method in METHODS {
        let description = s.ok("api.describe", json!({"method":method})).await;
        assert_eq!(description["method"]["grant"], "run");
        assert_eq!(description["method"]["mutation"], true);
        assert!(description["inputSchema"]["properties"]["expectedHeadTurnId"].is_object());
        s.denied(reader, method, point(&source, method), "forbidden")
            .await;
        s.denied(runner, method, point(&other, method), "forbidden")
            .await;
        let mut mixed = point(&source, method);
        mixed["turnId"] = other["turnId"].clone();
        s.denied(runner, method, mixed, "not_found").await;
    }
    let (status, fork) = s.call(runner, "thread.fork", &point(&source, "fork")).await;
    assert_eq!(status, StatusCode::OK);
    let active = s.next(&fork, "wait").await;
    s.until(&active, |v| {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["text"] == "waiting")
    })
    .await;
    s.denied(runner, "turn.retry", point(&source, "retry"), "busy")
        .await;
    s.ok("turn.cancel", point(&active, "stop")).await;
    s.status(&active, "cancelled").await;
    let bind = |request: &str, path: &str, trusted: bool| {
        json!({"requestId":request,"projectId":a,
        "path":tmp.path().join(path),"trusted":trusted})
    };
    s.ok("project.bind", bind("untrust", "a", false)).await;
    s.denied(runner, "turn.retry", point(&source, "retry"), "untrusted")
        .await;
    fs::create_dir(tmp.path().join("replacement")).unwrap();
    s.ok("project.bind", bind("move", "replacement", true))
        .await;
    s.denied(
        runner,
        "turn.retry",
        point(&source, "retry"),
        "checkout_unavailable",
    )
    .await;
    s.denied(
        runner,
        "turn.start",
        json!({"requestId":"bad","threadId":fork["threadId"],
        "prompt":"unavailable"}),
        "checkout_unavailable",
    )
    .await;
    s.ok("project.bind", bind("restore", "a", true)).await;
    let (status, retry) = s.call(runner, "turn.retry", &point(&source, "retry")).await;
    assert_eq!(status, StatusCode::OK);
    s.status(&retry, "completed").await;
    // Failures leave neither an orphaned branch nor a receipt.
    let visible = s
        .ok("thread.list", json!({"projectId":a,"includeArchived":true}))
        .await;
    assert_eq!(visible["threads"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_long_failed_history_can_branch_again_at_an_earlier_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::start(&tmp.path().join("state"), false).await;
    let a = s.project(tmp.path(), "a").await;
    let mut head = s
        .ok(
            "thread.start",
            json!({"requestId":"start","projectId":a,"prompt":"crash"}),
        )
        .await;
    s.status(&head, "failed").await;
    for _ in 1..34 {
        head = s.next(&head, "crash").await;
        s.status(&head, "failed").await;
    }
    let fork = s.ok("thread.fork", point(&head, "fork")).await;
    let branch = s.status(&fork, "failed").await;
    assert_eq!(branch["turns"].as_array().unwrap().len(), 34);
    assert_eq!(branch["items"].as_array().unwrap().len(), 34);
    for (index, turn) in branch["turns"].as_array().unwrap().iter().enumerate() {
        assert_eq!(turn["number"], index + 1);
        assert_eq!(turn["threadId"], fork["threadId"]);
        assert_eq!(turn["status"], "failed");
        assert_eq!(turn["error"], "worker_failed");
        assert_eq!(turn["turnId"], branch["items"][index]["turnId"]);
    }
    let retry = s
        .ok("turn.retry", point(&branch["turns"][1], "retry"))
        .await;
    let again = s.status(&retry, "failed").await;
    assert_eq!(again["turns"].as_array().unwrap().len(), 2);
    let next = s.next(&retry, "recover").await;
    let recovered = s.status(&next, "completed").await;
    assert_eq!(recovered["turns"][2]["number"], 3);
    assert_eq!(contents(&recovered).last(), Some(&("assistant", "recover")));
}

#[tokio::test]
async fn a_branch_starts_fresh_then_resumes_only_its_own_provider_session() {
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
            "Skipping local scripted history check. Requires Node and sandbox-exec or Bubblewrap."
        );
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::start(&tmp.path().join("state"), true).await;
    let a = s.project(tmp.path(), "a").await;
    let account = s
        .ok(
            "account.save",
            json!({"requestId":"account","name":"Scripted fixture",
        "agent":"codex","credential":"synthetic-history-sample"}),
        )
        .await;
    let source = s
        .ok(
            "thread.start",
            json!({"requestId":"source","agent":"codex","accountId":account["accountId"],
        "projectId":a,"prompt":"resume-check"}),
        )
        .await;
    let first = s.status(&source, "completed").await;
    assert_eq!(contents(&first).last(), Some(&("assistant", "fresh")));
    let head = s.next(&source, "resume-check").await;
    let resumed = s.status(&head, "completed").await;
    assert_eq!(contents(&resumed).last(), Some(&("assistant", "resumed")));
    let limited = s
        .ok(
            "client.issue",
            json!({"requestId":"limited","projectId":a,"scopes":["run"]}),
        )
        .await;
    let limited = limited["token"].as_str().unwrap();
    s.denied(limited, "turn.retry", point(&head, "denied"), "forbidden")
        .await;
    let authorized = s
        .ok(
            "client.issue",
            json!({"requestId":"authorized","projectId":a,"scopes":["run"],
        "accountId":account["accountId"]}),
        )
        .await;
    let authorized = authorized["token"].as_str().unwrap();
    for method in METHODS {
        let (status, branch) = s.call(authorized, method, &point(&head, method)).await;
        assert_eq!(status, StatusCode::OK);
        let live = if method == "turn.retry" {
            branch.clone()
        } else {
            s.denied(
                limited,
                "turn.start",
                json!({"requestId":method,"threadId":branch["threadId"],
                "prompt":"denied"}),
                "forbidden",
            )
            .await;
            s.next(&branch, "resume-check").await
        };
        let first = s.status(&live, "completed").await;
        assert_eq!(contents(&first).last(), Some(&("assistant", "fresh")));
        let next = s.next(&branch, "resume-check").await;
        let later = s.status(&next, "completed").await;
        assert_eq!(contents(&later).last(), Some(&("assistant", "resumed")));
    }
    s.ok(
        "account.remove",
        json!({"requestId":"remove","accountId":account["accountId"]}),
    )
    .await;
    s.denied(
        authorized,
        "turn.retry",
        point(&head, "removed"),
        "not_found",
    )
    .await;
}
