//! Drive the real command dispatcher, worker and encrypted store. The only
//! substitute is a scripted process in the sandbox without network or Keychain.
use std::{path::Path, sync::Arc, time::Duration};

use base64::Engine;
use miso_store::kinds;
use serde_json::{Value, json};
use tokio::time::timeout;

use crate::{App, B64, Control, Providers};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/claude-replay.mjs"
);
const FIRST: &str = "First request: café\n\"second line\" 🚀";

fn scripted_peer_available() -> bool {
    Path::new("/usr/bin/sandbox-exec").is_file()
        && ["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]
            .iter()
            .any(|p| Path::new(p).is_file())
}

struct Server {
    runtime: crate::Runtime,
    app: Arc<App>,
    control: Control,
}

impl Server {
    async fn open(root: &Path) -> Self {
        let providers = Providers {
            claude: Some(FIXTURE.into()),
            // Admission requires this. Unit-test workers always run offline.
            network: true,
            ..Providers::default()
        };
        let (runtime, _, control) = crate::open(
            &root.join("profile"),
            "scripted Claude history test",
            providers,
            Some(([127, 0, 0, 1], 8765).into()),
            true,
        )
        .await
        .unwrap();
        Self {
            runtime,
            app: control.app(),
            control,
        }
    }

    async fn stop(self) {
        self.control.shutdown().await;
        drop((self.runtime, self.app));
    }

    fn call(&self, method: &str, mut input: Value) -> Value {
        if method != "thread.read" && input.get("requestId").is_none() {
            input["requestId"] = json!(crate::uid());
        }
        self.app
            .execute(self.app.owner, method, input)
            .unwrap_or_else(|error| panic!("{method}: {error:?}"))
    }

    fn start(&self, root: &Path) -> Value {
        let path = root.join("project");
        std::fs::create_dir(&path).unwrap();
        let project = self.call("project.register", json!({"path":path,"trusted":true}));
        let account = self.call("account.save", json!({"agent":"claude","name":"Fixture"}));
        self.call(
            "account.bind",
            json!({"accountId":account["accountId"],"connected":true}),
        );
        self.call(
            "thread.start",
            json!({
                "projectId":project["projectId"],"agent":"claude","model":"haiku",
                "accountId":account["accountId"],"prompt":FIRST
            }),
        )
    }

    fn next(&self, thread: &Value, prompt: &str) -> Value {
        self.call(
            "turn.start",
            json!({"threadId":thread["threadId"],"prompt":prompt}),
        )
    }

    async fn observe(&self, receipt: &Value, expected: &str) -> Value {
        let mut events = self.app.bus.subscribe();
        timeout(Duration::from_secs(15), async {
            loop {
                let snapshot = self.call(
                    "thread.read",
                    json!({"threadId":receipt["threadId"],"limit":1}),
                );
                assert_eq!(snapshot["thread"]["turnId"], receipt["turnId"]);
                let status = &snapshot["thread"]["status"];
                if status == expected && snapshot["items"][1]["role"] == "assistant" {
                    return snapshot;
                }
                assert_eq!(
                    status, "running",
                    "expected {expected}, error {:?}",
                    snapshot["turns"][0]["error"]
                );
                events.recv().await.unwrap();
            }
        })
        .await
        .unwrap_or_else(|_| panic!("Claude did not reach {expected}"))
    }

    async fn check(&self, receipt: &Value, status: &str, prompt: &str, prior: &[Value]) -> Value {
        let snapshot = self.observe(receipt, status).await;
        let marker = self
            .app
            .lock()
            .unwrap()
            .local(kinds::SESSION, receipt["threadId"].as_str().unwrap())
            .unwrap();
        assert_eq!(marker.as_deref(), Some("claude-replay-v1"));
        assert!(!snapshot.to_string().contains("private-ephemeral-session"));
        let items = snapshot["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["role"], "user");
        assert_eq!(items[0]["text"], prompt);
        let answer = items[1]["text"].as_str().unwrap();
        let input = String::from_utf8(B64.decode(answer).unwrap()).unwrap();
        if prior.is_empty() {
            assert_eq!(input, prompt);
        } else {
            let (history, current) = input
                .strip_prefix("Earlier conversation (JSON):\n")
                .unwrap()
                .split_once("\n\nCurrent request:\n")
                .unwrap();
            assert_eq!(current, prompt);
            let history: Value = serde_json::from_str(history).unwrap();
            assert_eq!(history, json!({"truncated":false,"turns":prior}));
        }
        json!([{"role":"user","text":prompt},{"role":"assistant","text":answer}])
    }
}

#[tokio::test(flavor = "current_thread")]
async fn restart_only_replays_completed_turns_once() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let s = Server::open(root).await;
    let thread = s.start(root);
    let first = s.check(&thread, "completed", FIRST, &[]).await;
    s.stop().await;

    let s = Server::open(root).await;
    let request =
        json!({"requestId":"second-turn","threadId":thread["threadId"],"prompt":"second"});
    let next = s.call("turn.start", request.clone());
    let second = s
        .check(&next, "completed", "second", std::slice::from_ref(&first))
        .await;
    let prior = [first, second];
    let failed = s.next(&thread, "fail-me");
    s.check(&failed, "failed", "fail-me", &[]).await;
    let interrupted = s.next(&thread, "interrupt-me");
    s.check(&interrupted, "running", "interrupt-me", &prior)
        .await;
    s.stop().await;

    let s = Server::open(root).await;
    // A client can retry after losing the receipt. The head stays put.
    assert_eq!(s.call("turn.start", request), next);
    s.check(&interrupted, "interrupted", "interrupt-me", &prior)
        .await;
    let resumed = s.next(&thread, "after restart");
    s.check(&resumed, "completed", "after restart", &prior)
        .await;
    s.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn fork_and_rewind_replay_only_branch_local_turns() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let s = Server::open(root).await;
    let thread = s.start(root);
    s.check(&thread, "completed", FIRST, &[]).await;
    let head = s.next(&thread, "source suffix");
    s.check(&head, "completed", "source suffix", &[]).await;
    let point = json!({
        "threadId":thread["threadId"],
        "turnId":thread["turnId"],
        "expectedHeadTurnId":head["turnId"]
    });
    let mut branches = Vec::new();
    for method in ["thread.fork", "thread.rewind"] {
        let branch = s.call(method, point.clone());
        assert_eq!(branch["origin"]["providerContext"], "fresh");
        let inherited = s.observe(&branch, "completed").await;
        assert_eq!(inherited["items"][0]["text"], FIRST);
        let local = s.next(&branch, method);
        let turn = s.check(&local, "completed", method, &[]).await;
        branches.push((branch, turn));
    }
    s.stop().await;

    let s = Server::open(root).await;
    for (branch, turn) in branches {
        let next = s.next(&branch, "branch continuation");
        s.check(&next, "completed", "branch continuation", &[turn])
            .await;
    }
    s.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn failed_and_interrupted_replies_survive_a_fresh_retry() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::open(tmp.path()).await;
    let thread = s.start(tmp.path());
    let first = s.check(&thread, "completed", FIRST, &[]).await;
    for (prompt, status, code) in [
        ("usage", "failed", Some("usage_limit")),
        ("rate", "failed", Some("rate_limited")),
        ("timeout", "failed", Some("timeout")),
        ("disconnect", "interrupted", None),
    ] {
        let failed = s.next(&thread, prompt);
        let original = s.observe(&failed, status).await;
        assert_eq!(original["turns"][0]["error"], json!(code));
        assert!(!original.to_string().contains("private diagnostic"));
        // The first failure shares the initial process. After that each
        // failed attempt must get a fresh worker with only completed turns.
        let prior = if prompt == "usage" {
            &[][..]
        } else {
            std::slice::from_ref(&first)
        };
        s.check(&failed, status, prompt, prior).await;

        // A retry gets the original prompt once in a fresh provider context.
        let request = json!({
            "requestId":crate::uid(), "threadId":thread["threadId"],
            "turnId":failed["turnId"], "expectedHeadTurnId":failed["turnId"]
        });
        let retry = s.call("turn.retry", request.clone());
        assert_ne!(retry["threadId"], thread["threadId"]);
        s.check(&retry, "completed", prompt, &[]).await;
        assert_eq!(s.call("turn.retry", request), retry);
        // The local database sequence advances when the retry is recorded.
        let source = s.observe(&failed, status).await;
        for key in ["thread", "turns", "items"] {
            assert_eq!(source[key], original[key]);
        }
    }
    s.stop().await;
}

#[tokio::test(flavor = "current_thread")]
async fn failed_attempts_do_not_displace_completed_history() {
    if !scripted_peer_available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let s = Server::open(tmp.path()).await;
    let thread = s.start(tmp.path());
    let first = s.check(&thread, "completed", FIRST, &[]).await;
    for _ in 0..miso_agents::CLAUDE_HISTORY_LIMIT {
        let failed = s.next(&thread, "fail-me");
        s.observe(&failed, "failed").await;
    }
    let next = s.next(&thread, "after failures");
    s.check(&next, "completed", "after failures", &[first])
        .await;
    s.stop().await;
}
