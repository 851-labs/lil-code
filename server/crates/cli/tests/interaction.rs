//! Disposable profiles, loopback-only peers and checked-in protocol fixtures.
#[path = "support/agents.rs"]
mod agents;
mod support;
use support::Server;

use std::{fs, path::Path, time::Duration};

use futures_util::TryStreamExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use tokio::{io::AsyncBufReadExt, time::timeout};
use tokio_util::io::StreamReader;

const LIMIT: Duration = Duration::from_secs(15);
const SAMPLE: &str = "local-synthetic-test-key";

impl Server {
    async fn start(profile: &Path) -> Self {
        let mut cmd = Self::command(profile);
        cmd.args(["--port", "0"])
            .arg("--codex")
            .arg(agents::fixture("codex.mjs"))
            .arg("--opencode")
            .arg(agents::fixture("opencode.mjs"));
        Self::spawn(cmd, "disposable activity tests", LIMIT).await
    }

    async fn call(&self, token: &str, method: &str, params: &Value) -> (StatusCode, Value) {
        let response = self.send(token, method, params).await;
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
    async fn wait(&self, turn: &Value, desired: &str) -> Value {
        timeout(LIMIT, async {
            let stream = self
                .http
                .get(format!("{}/v1/events", self.base))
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
                    let _: miso_protocol::Snapshot =
                        serde_json::from_value(snapshot.clone()).unwrap();
                    return snapshot;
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
        "questionId":snapshot["question"]["questionId"],"answers":[{"fieldId":"1","value":"Brief"}]})
}
fn kinds(snapshot: &Value) -> Vec<&str> {
    snapshot["entries"]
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
            json!({"requestId":"start","agent":"fake","projectId":project,"prompt":"entries"}),
        )
        .await;
    let snapshot = a.wait(&turn, "waiting").await;
    assert_eq!(snapshot["pending"], json!([]));
    assert_eq!(
        kinds(&snapshot),
        ["message", "plan", "message", "tool", "compaction"]
    );
    assert_eq!(
        snapshot["question"]["fields"][0]["options"][0]["label"],
        "Brief"
    );
    assert_eq!(snapshot["question"]["fields"][0]["allowText"], false);
    let latest = json!({"threadId":turn["threadId"]});
    assert_eq!(
        a.ok("thread.read", latest.clone()).await["entries"],
        snapshot["entries"]
    );
    let remote = b.wait(&turn, "waiting").await;
    assert!(remote["question"].is_null());
    assert_eq!(remote["entries"], snapshot["entries"]);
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
    let done = a.wait(&turn, "completed").await;
    assert!(done["question"].is_null());
    assert_eq!(
        kinds(&done),
        [
            "message",
            "plan",
            "message",
            "tool",
            "compaction",
            "question",
            "message"
        ]
    );
    for (index, entry) in done["entries"].as_array().unwrap().iter().enumerate() {
        assert_eq!(entry["position"], index + 1);
        if let Some(previous) = snapshot["entries"].get(index) {
            assert_eq!(entry["entryId"], previous["entryId"]);
        }
    }
    assert_eq!(snapshot["entries"][1]["steps"][0]["status"], "inProgress");
    assert_eq!(done["entries"][1]["steps"][0]["status"], "completed");
    for i in [3, 4] {
        assert_eq!(snapshot["entries"][i]["state"], "running");
        assert_eq!(done["entries"][i]["state"], "completed");
    }
    assert_eq!(done["entries"][5]["answers"], answer["answers"]);
    assert_eq!(done["entries"][5]["entryId"], answer["questionId"]);
    assert_eq!(b.wait(&turn, "completed").await["entries"], done["entries"]);
    let fork = a
        .ok(
            "thread.fork",
            json!({"requestId":"fork","threadId":turn["threadId"],"turnId":turn["turnId"]}),
        )
        .await;
    let history = a
        .ok("thread.read", json!({"threadId":fork["threadId"]}))
        .await;
    assert_eq!(kinds(&history), kinds(&done));
    for (old, new) in done["entries"]
        .as_array()
        .unwrap()
        .iter()
        .zip(history["entries"].as_array().unwrap())
    {
        assert_ne!(old["entryId"], new["entryId"]);
        let mut expected = old.clone();
        expected["entryId"] = new["entryId"].clone();
        expected["threadId"] = fork["threadId"].clone();
        expected["turnId"] = fork["turnId"].clone();
        assert_eq!(new, &expected);
    }
    assert!(history["question"].is_null());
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
            json!({"requestId":"next","threadId":turn["threadId"],"prompt":"entries"}),
        )
        .await;
    let pending = a.wait(&next, "waiting").await;
    let mut stale = answer;
    stale["turnId"] = next["turnId"].clone();
    a.reject(&a.owner, "question.respond", stale, "stale_question")
        .await;
    a.child.kill().await.unwrap();
    let a = Server::start(&profile).await;
    let recovered = a.wait(&next, "interrupted").await;
    assert!(recovered["question"].is_null());
    assert_eq!(recovered["entries"][4]["state"], "completed");
    assert!(recovered["turns"][0]["finishedAt"].is_number());
    assert_eq!(recovered["entries"][3]["state"], "interrupted");
    assert_eq!(
        a.ok(
            "thread.read",
            json!({"threadId":turn["threadId"],"before":2})
        )
        .await["entries"],
        done["entries"]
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
            json!({"requestId":"cancel-test","threadId":turn["threadId"],"prompt":"entries"}),
        )
        .await;
    let pending = a.wait(&cancel, "waiting").await;
    a.ok(
        "turn.cancel",
        json!({"requestId":"cancel","threadId":turn["threadId"],"turnId":cancel["turnId"]}),
    )
    .await;
    let cancelled = a.wait(&cancel, "cancelled").await;
    assert!(cancelled["question"].is_null());
    assert_eq!(cancelled["entries"][4]["state"], "completed");
    assert!(cancelled["turns"][0]["finishedAt"].is_number());
    assert_eq!(cancelled["entries"][3]["state"], "interrupted");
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
            let pending = s.wait(&start, "waiting").await;
            assert_eq!(kinds(&pending), ["message", "plan", "message"]);
            assert_eq!(pending["entries"][1]["steps"][0]["status"], "inProgress");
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
        let activity = s.wait(&start, "completed").await;
        let text = activity["entries"].to_string();
        assert!(!text.contains("local-synthetic-"));
        assert!(!text.contains("test-key"));
        if agent == "codex" {
            assert!(text.contains("[redacted]"));
            assert_eq!(kinds(&activity), ["message", "plan", "message", "question"]);
            assert_eq!(activity["entries"][3]["state"], "answered");
        } else {
            assert_eq!(kinds(&activity), ["message", "plan", "tool", "message"]);
            let tool = &activity["entries"][2];
            assert_eq!(
                tool["call"],
                json!({"type":"command","command":null,"exitCode":null})
            );
            assert_eq!(tool["state"], "completed");
            assert_eq!(tool["output"], "[redacted]");
        }
        assert_eq!(activity["entries"][1]["steps"][0]["status"], "completed");
        assert!(activity["question"].is_null());
    }
    let start=s.ok("turn.start",json!({"requestId":"ask-dismiss","prompt":"question-dismiss","threadId":codex["threadId"]})).await;
    let pending = s.wait(&start, "waiting").await;
    let mut decline = json!({"requestId":"dismiss","threadId":start["threadId"],"turnId":start["turnId"],"questionId":pending["question"]["questionId"]});
    for _ in 0..2 {
        assert_eq!(s.ok("question.dismiss", decline.clone()).await["ok"], true);
    }
    let activity = s.wait(&start, "completed").await;
    assert!(activity["question"].is_null());
    assert_eq!(kinds(&activity), ["message", "question", "message"]);
    assert_eq!(activity["entries"][1]["state"], "dismissed");
    assert_eq!(activity["entries"][1]["answers"], json!([]));
    assert!(activity["entries"].to_string().contains("declined"));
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
        let activity = s.wait(&start, "completed").await;
        assert!(activity["question"].is_null());
        assert!(kinds(&activity).iter().all(|kind| *kind == "message"));
    }
}

#[tokio::test]
async fn codex_phases_compaction_and_checkout_policy_are_visible_in_order() {
    if !["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
        .iter()
        .any(|p| Path::new(p).is_file())
        || !["/usr/bin/sandbox-exec", "/bin/bwrap", "/usr/bin/bwrap"]
            .iter()
            .any(|p| Path::new(p).is_file())
    {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let server = Server::start(&root.path().join("owner")).await;
    let project = server.project(root.path()).await;
    let account = server
        .ok(
            "account.save",
            json!({"requestId":"account","agent":"codex","name":"Fixture","credential":SAMPLE}),
        )
        .await;
    for (prompt, access) in [
        ("entry-phases", "none"),
        ("entry-phases", "read"),
        ("entry-private", "read"),
        ("entry-search", "read"),
        ("entry-list", "read"),
    ] {
        let start=server.ok("thread.start",json!({"requestId":format!("{prompt}-{access}"),"projectId":project,
            "agent":"codex","model":"openai/test","accountId":account["accountId"],"prompt":prompt,"access":access})).await;
        let view = server.wait(&start, "completed").await;
        let entries = &view["entries"];
        match prompt {
            "entry-phases" => {
                assert_eq!(
                    kinds(&view),
                    ["message", "message", "compaction", "message"]
                );
                assert_eq!(entries[1]["phase"], "progress");
                assert_eq!(entries[1]["text"], "Working.");
                assert_eq!(entries[2]["state"], "completed");
                assert_eq!(entries[3]["phase"], "answer");
                assert_eq!(entries[3]["text"], "Done");
            }
            "entry-private" => {
                assert_eq!(entries[1]["call"], json!({"type":"read","path":null}));
                assert_eq!(entries[1]["state"], "failed");
                assert!(!entries.to_string().contains(".env"));
            }
            "entry-search" => assert_eq!(
                entries[1]["call"],
                json!({"type":"search","query":"needle","scope":"files"})
            ),
            _ => assert_eq!(entries[1]["call"], json!({"type":"list","path":""})),
        }
    }
}
