//! Disposable profiles, loopback-only peers and checked-in protocol fixtures.
use std::{fs, path::Path, process::Stdio, time::Duration};

use futures_util::TryStreamExt;
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};
use tokio_util::io::StreamReader;

const LIMIT: Duration = Duration::from_secs(15);
const SAMPLE: &str = "local-synthetic-test-key";

struct Server {
    child: Child,
    client: Client,
    url: String,
    owner: String,
}

impl Server {
    async fn start(profile: &Path) -> Self {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let mut child = Command::new(env!("CARGO_BIN_EXE_lil-code"))
            .env_clear()
            .args(["serve", "--profile"])
            .arg(profile)
            .args(["--port", "0", "--passphrase-stdin", "--print-token"])
            .arg("--codex")
            .arg(fixtures.join("codex.mjs"))
            .arg("--opencode")
            .arg(fixtures.join("opencode.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"disposable activity tests\n")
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
        let url = ready["url"].as_str().unwrap().to_owned();
        assert!(url.starts_with("http://127.0.0.1:"));
        Self {
            child,
            url,
            owner: ready["token"].as_str().unwrap().into(),
            client: Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(LIMIT)
                .build()
                .unwrap(),
        }
    }

    async fn call(&self, token: &str, method: &str, params: &Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(format!("{}/v1/{method}", self.url))
            .bearer_auth(token)
            .json(params)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let raw = response.text().await.unwrap();
        for forbidden in [
            SAMPLE,
            "private-field",
            "private-call",
            "private-title",
            "private-item",
            "private-request",
            "WRONG",
        ] {
            assert!(!raw.contains(forbidden), "{method} leaked provider details");
        }
        (status, serde_json::from_str(&raw).unwrap())
    }
    async fn ok(&self, method: &str, params: Value) -> Value {
        let (status, value) = self.call(&self.owner, method, &params).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{method} failed {:?}",
            value["error"]
        );
        value
    }
    async fn reject(&self, token: &str, method: &str, params: Value, code: &str) {
        let (status, error) = self.call(token, method, &params).await;
        assert!(status.is_client_error());
        assert_eq!(error["error"]["code"], code);
    }
    async fn project(&self, root: &Path) -> Value {
        let path = root.join("fixture");
        fs::create_dir(&path).unwrap();
        self.ok(
            "project.register",
            json!({"requestId":"project","path":path,"trusted":true}),
        )
        .await["projectId"]
            .clone()
    }

    // Reconnect for each check. Refresh from a snapshot on ready, then only
    // on changes. No polling, snapshot replay assumption or SSE payload data.
    async fn wait(&self, turn: &Value, desired: &str) -> (Value, Value) {
        timeout(LIMIT, async {
            let stream = self
                .client
                .get(format!("{}/v1/events", self.url))
                .bearer_auth(&self.owner)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .bytes_stream()
                .map_err(std::io::Error::other);
            let mut lines = StreamReader::new(stream).lines();
            let mut event = "ready";
            loop {
                let line = lines.next_line().await.unwrap().expect("stream ended");
                let Some(name) = line.strip_prefix("event:") else {
                    continue;
                };
                assert_eq!(name.trim(), event);
                let data = lines.next_line().await.unwrap().unwrap();
                let hint: Value =
                    serde_json::from_str(data.strip_prefix("data:").unwrap()).unwrap();
                assert!(
                    hint == json!({})
                        || (event == "changed" && hint == json!({"projectId":hint["projectId"]}))
                );
                event = "changed";
                let (status, snapshot) = self
                    .call(
                        &self.owner,
                        "thread.read",
                        &json!({"threadId":turn["threadId"],"limit":1}),
                    )
                    .await;
                if status == StatusCode::NOT_FOUND {
                    continue;
                }
                assert_eq!(status, StatusCode::OK);
                let state = snapshot["thread"]["status"].as_str().unwrap();
                if state == desired {
                    let interaction = self.ok("interaction.read", turn.clone()).await;
                    let _: lil_code_protocol::InteractionSnapshot =
                        serde_json::from_value(interaction.clone()).unwrap();
                    return (snapshot, interaction);
                }
                assert!(
                    matches!(state, "running" | "waiting" | "stopping"),
                    "Expected {desired}, got {state}"
                );
            }
        })
        .await
        .expect("missing SSE refresh")
    }
}
fn answers(turn: &Value, snapshot: &Value) -> Value {
    json!({"requestId":"answer","threadId":turn["threadId"],"turnId":turn["turnId"],
        "questionId":snapshot["pending"]["questionId"],"answers":[{"fieldId":"1","value":"Brief"}]})
}
fn kinds(snapshot: &Value) -> Vec<&str> {
    snapshot["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn only_a_current_question_on_the_owner_accepts_an_exact_answer() {
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("owner");
    let mut a = Server::start(&profile).await;
    let b = Server::start(&root.path().join("replica")).await;
    let invite = a.ok("device.invite", json!({"requestId":"invite"})).await;
    b.ok(
        "device.join",
        json!({"requestId":"join","code":invite["code"]}),
    )
    .await;
    let project = a.project(root.path()).await;
    let turn = a
        .ok(
            "thread.start",
            json!({"requestId":"start","agent":"fake","projectId":project,"prompt":"question"}),
        )
        .await;
    let (thread, snapshot) = a.wait(&turn, "waiting").await;
    assert_eq!(thread["pending"], json!([]));
    assert_eq!(
        kinds(&snapshot),
        ["planUpdated", "toolStarted", "toolUpdated"]
    );
    assert_eq!(
        snapshot["pending"]["fields"][0]["options"][0]["label"],
        "Brief"
    );
    assert_eq!(snapshot["pending"]["fields"][0]["allowText"], false);
    let latest = json!({"threadId":turn["threadId"]});
    assert_eq!(a.ok("interaction.read", latest.clone()).await, snapshot);
    let (_, remote) = b.wait(&turn, "waiting").await;
    assert!(remote["pending"].is_null());
    assert_eq!(remote["events"], snapshot["events"]);
    let answer = answers(&turn, &snapshot);
    b.reject(&b.owner, "question.respond", answer.clone(), "wrong_owner")
        .await;
    let approve = a
        .ok(
            "client.issue",
            json!({"requestId":"grant","scopes":["read","approve"]}),
        )
        .await;
    a.reject(
        approve["token"].as_str().unwrap(),
        "question.respond",
        answer.clone(),
        "forbidden",
    )
    .await;
    a.reject(
        &a.owner,
        "approval.respond",
        json!({"requestId":"foreign","threadId":turn["threadId"],
        "turnId":turn["turnId"],"approvalId":answer["questionId"],"decision":"allowOnce"}),
        "stale_approval",
    )
    .await;
    for (key, value, code) in [
        ("questionId", json!("missing"), "stale_question"),
        ("turnId", json!("missing"), "stale_question"),
        ("threadId", json!("missing"), "not_found"),
        ("decision", json!("allowOnce"), "invalid_params"),
        ("answers", json!([]), "invalid_params"),
        (
            "answers",
            json!([{"fieldId":"1","value":"Brief","extra":1}]),
            "invalid_params",
        ),
        (
            "answers",
            json!([{"fieldId":"1","value":"other"}]),
            "invalid_params",
        ),
        (
            "answers",
            json!([{"fieldId":"x","value":"Brief"}]),
            "invalid_params",
        ),
    ] {
        let mut wrong = answer.clone();
        wrong[key] = value;
        a.reject(&a.owner, "question.respond", wrong, code).await;
    }
    let run = a
        .ok(
            "client.issue",
            json!({"requestId":"run","scopes":["run"],"projectId":project}),
        )
        .await;
    let token = run["token"].as_str().unwrap();
    for _ in 0..2 {
        assert_eq!(
            a.call(token, "question.respond", &answer).await.0,
            StatusCode::OK
        );
    }
    let (_, done) = a.wait(&turn, "completed").await;
    assert!(done["pending"].is_null());
    assert_eq!(
        kinds(&done),
        [
            "planUpdated",
            "toolStarted",
            "toolUpdated",
            "questionAnswered",
            "toolEnded",
            "planUpdated"
        ]
    );
    assert_eq!(done["events"][3]["answers"], answer["answers"]);
    assert_eq!(done["events"][1]["toolId"], done["events"][4]["toolId"]);
    assert_eq!(b.wait(&turn, "completed").await.1["events"], done["events"]);
    let fork = a
        .ok(
            "thread.fork",
            json!({"requestId":"fork","threadId":turn["threadId"],"turnId":turn["turnId"]}),
        )
        .await;
    let history = a
        .ok("interaction.read", json!({"threadId":fork["threadId"]}))
        .await;
    assert_eq!(history["events"], done["events"]);
    assert!(history["pending"].is_null());
    a.reject(
        &a.owner,
        "question.respond",
        answer.clone(),
        "stale_question",
    )
    .await;

    let next = a
        .ok(
            "turn.start",
            json!({"requestId":"next","threadId":turn["threadId"],"prompt":"question"}),
        )
        .await;
    let (_, pending) = a.wait(&next, "waiting").await;
    let mut stale = answer;
    stale["turnId"] = next["turnId"].clone();
    a.reject(&a.owner, "question.respond", stale, "stale_question")
        .await;
    a.child.kill().await.unwrap();
    let a = Server::start(&profile).await;
    let (_, recovered) = a.wait(&next, "interrupted").await;
    assert!(recovered["pending"].is_null());
    assert_eq!(recovered["events"][3]["outcome"], "interrupted");
    assert_eq!(
        a.ok("interaction.read", turn.clone()).await["events"],
        done["events"]
    );
    a.reject(
        &a.owner,
        "question.respond",
        answers(&next, &pending),
        "stale_question",
    )
    .await;

    let cancel = a
        .ok(
            "turn.start",
            json!({"requestId":"cancel-test","threadId":turn["threadId"],"prompt":"question"}),
        )
        .await;
    let (_, pending) = a.wait(&cancel, "waiting").await;
    a.ok(
        "turn.cancel",
        json!({"requestId":"cancel","threadId":turn["threadId"],"turnId":cancel["turnId"]}),
    )
    .await;
    let (_, cancelled) = a.wait(&cancel, "cancelled").await;
    assert!(cancelled["pending"].is_null());
    assert_eq!(cancelled["events"][3]["outcome"], "interrupted");
    a.reject(
        &a.owner,
        "question.respond",
        answers(&cancel, &pending),
        "stale_question",
    )
    .await;
}

#[tokio::test]
async fn normalized_provider_activity_and_nonsecret_codex_questions() {
    let available = |paths: &[&str]| paths.iter().any(|p| Path::new(p).is_file());
    if !available(&["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"])
        || !available(&["/usr/bin/sandbox-exec", "/bin/bwrap", "/usr/bin/bwrap"])
    {
        eprintln!("Skipping scripted providers, requires Node and the OS sandbox");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let s = Server::start(&root.path().join("owner")).await;
    let project = s.project(root.path()).await;
    let mut codex = Value::Null;
    for agent in ["codex", "opencode"] {
        let account = s.ok("account.save",json!({"requestId":format!("account-{agent}"),"agent":agent,"name":"Fixture","credential":SAMPLE})).await;
        let start = s.ok("thread.start",json!({"requestId":agent,"projectId":project,"agent":agent,"accountId":account["accountId"],
            "model":"openai/test","prompt":if agent == "codex" {"question"} else {"activity"}})).await;
        if agent == "codex" {
            codex = start.clone();
            let (_, pending) = s.wait(&start, "waiting").await;
            assert_eq!(
                kinds(&pending),
                ["planUpdated", "toolStarted", "toolUpdated", "toolEnded"]
            );
            let mut response = answers(&start, &pending);
            response["answers"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"fieldId":"2","value":"Sample"}));
            let restricted = s
                .ok(
                    "client.issue",
                    json!({"requestId":"limited","scopes":["run"],"projectId":project}),
                )
                .await;
            s.reject(
                restricted["token"].as_str().unwrap(),
                "question.respond",
                response.clone(),
                "forbidden",
            )
            .await;
            for invalid in [
                json!({"fieldId":"1","value":"Brief"}),
                json!({"fieldId":"2","value":SAMPLE}),
                json!({"fieldId":"2","value":" "}),
            ] {
                let mut bad = response.clone();
                bad["answers"][0] = invalid;
                s.reject(&s.owner, "question.respond", bad, "invalid_params")
                    .await;
            }
            s.ok("question.respond", response).await;
        }
        let (thread, activity) = s.wait(&start, "completed").await;
        let text = thread["items"].to_string();
        assert!(text.contains("[redacted]"));
        assert!(!text.contains("local-synthetic-"));
        assert!(!text.contains("test-key"));
        assert_eq!(activity["events"][0]["steps"][0]["status"], "inProgress");
        assert_eq!(activity["events"][1]["tool"], "command");
        assert_eq!(activity["events"][2]["progress"], "output");
        assert_eq!(activity["events"][3]["outcome"], "completed");
        assert_eq!(
            activity["events"][1]["toolId"],
            activity["events"][3]["toolId"]
        );
        assert_eq!(
            activity["events"].as_array().unwrap().last().unwrap()["steps"][0]["status"],
            "completed"
        );
        assert!(activity["pending"].is_null());
    }
    let start=s.ok("turn.start",json!({"requestId":"ask-dismiss","prompt":"question-dismiss","threadId":codex["threadId"]})).await;
    let (_, pending) = s.wait(&start, "waiting").await;
    let mut decline = json!({"requestId":"dismiss","threadId":start["threadId"],"turnId":start["turnId"],"questionId":pending["pending"]["questionId"]});
    for _ in 0..2 {
        assert_eq!(s.ok("question.dismiss", decline.clone()).await["ok"], true);
    }
    let (snapshot, activity) = s.wait(&start, "completed").await;
    assert!(activity["pending"].is_null());
    assert_eq!(kinds(&activity), ["questionDismissed"]);
    assert!(snapshot["items"].to_string().contains("declined"));
    decline["requestId"] = json!("late-dismiss");
    s.reject(&s.owner, "question.dismiss", decline, "stale_question")
        .await;
    for case in [
        "stale",
        "extra",
        "duplicate",
        "secret",
        "key",
        "mcp",
        "grant",
        "expire",
        "withdrawn",
    ] {
        let start = s.ok("turn.start",json!({"requestId":case,"prompt":format!("question-{case}"),"threadId":codex["threadId"]})).await;
        let (_, activity) = s.wait(&start, "completed").await;
        assert!(activity["pending"].is_null());
        assert!(kinds(&activity).is_empty());
    }
}
