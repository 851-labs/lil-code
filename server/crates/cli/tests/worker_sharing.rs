//! Exercise Codex multiplexing through the public HTTP API. The peer needs
//! neither a login nor network access. Only synthetic test data enters HOME.
#[path = "support/agents.rs"]
mod agents;
#[path = "support/json.rs"]
mod requests;
mod support;

use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{collections::HashSet, fs, path::Path, time::Duration};
use support::Server;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(15);
const LABELS: [&str; 4] = ["alpha", "beta", "gamma", "delta"];

fn available() -> bool {
    let has = |paths: &[&str]| paths.iter().any(|p| Path::new(p).is_file());
    let sandbox = (cfg!(target_os = "macos") && has(&["/usr/bin/sandbox-exec"]))
        || (cfg!(target_os = "linux") && has(&["/usr/bin/bwrap", "/bin/bwrap"]));
    if sandbox && has(&["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]) {
        return true;
    }
    eprintln!("Skipping worker sharing test. Requires Node and sandbox-exec or Bubblewrap.");
    false
}

impl Server {
    async fn boot(root: &Path) -> Self {
        let mut cmd = Self::command(&root.join("state"));
        cmd.env("HOME", root)
            .args(["--port", "0", "--codex"])
            .arg(agents::fixture("codex-sharing.mjs"));
        Self::spawn(cmd, "offline test passphrase", LIMIT).await
    }

    async fn account(&self, name: &str) -> Value {
        // Both accounts intentionally use the same fake key. Comparison of
        // key bytes alone must never make two accounts compatible.
        self.ok(
            "account.save",
            json!({
                "requestId": name, "name":name, "agent":"codex", "auth":"apiKey",
                "credential":"offline-sharing-fixture"
            }),
        )
        .await["accountId"]
            .clone()
    }

    async fn grant(&self, name: &str, account: &Value) -> String {
        self.ok(
            "client.issue",
            json!({
                "requestId":name,"accountId":account,"scopes":["run","read"]
            }),
        )
        .await["token"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    async fn project(&self, root: &Path, name: &str) -> Value {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("sample.txt"), name).unwrap();
        self.ok(
            "project.register",
            json!({
                "requestId":name, "path":path,"trusted":true
            }),
        )
        .await["projectId"]
            .clone()
    }

    // The trailing nonce is created by the peer once per process. It proves
    // which chats shared a live pipe even when PIDs are sandboxed.
    async fn answer(&self, token: &str, receipt: &Value, expected: &str, prompt: &str) -> Uuid {
        timeout(LIMIT, async {
            loop {
                let view = self
                    .ok_as(
                        token,
                        "thread.read",
                        json!({
                            "threadId":receipt["threadId"],"limit":1
                        }),
                    )
                    .await;
                assert_eq!(view["thread"]["turnId"], receipt["turnId"]);
                let raw = view.to_string();
                for private in [
                    "WRONG",
                    "offline-sharing-fixture",
                    "native-",
                    "private-project-content",
                    "still-authorized",
                ] {
                    assert!(
                        !raw.contains(private),
                        "misrouted or private provider output"
                    );
                }
                let items = view["items"].as_array().unwrap();
                assert_eq!(items[0]["text"], prompt);
                let answer: String = items
                    .iter()
                    .filter(|item| item["role"] == "assistant")
                    .map(|item| item["text"].as_str().unwrap())
                    .collect();
                let status = view["thread"]["status"].as_str().unwrap();
                if status == expected && !answer.is_empty() {
                    let (text, marker) = answer.rsplit_once(' ').unwrap();
                    assert_eq!(text, prompt);
                    return Uuid::parse_str(marker).unwrap();
                }
                assert!(
                    matches!(status, "running" | "stopping"),
                    "{prompt} ended {status}, {:?}",
                    view["turns"][0]["error"]
                );
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {expected} on {prompt}"))
    }

    async fn batch(
        &self,
        token: &str,
        account: &Value,
        phase: &str,
        previous: &[Value],
    ) -> (Vec<Value>, Uuid) {
        let responses = join_all(LABELS.iter().enumerate().map(|(i, label)| async move {
            let prompt = format!("{phase} {label}");
            let request = format!("{phase}-{label}");
            let receipt = if previous.is_empty() {
                self.ok_as(
                    token,
                    "thread.start",
                    json!({
                        "accountId":account, "model":"sample", "effort":"high",
                        "requestId":request, "prompt":prompt
                    }),
                )
                .await
            } else {
                self.ok_as(
                    token,
                    "turn.start",
                    json!({
                        "threadId":previous[i]["threadId"],
                        "expectedHeadTurnId":previous[i]["turnId"],
                        "requestId":request,"prompt":prompt
                    }),
                )
                .await
            };
            let state = if phase == "crash" {
                "interrupted"
            } else {
                "completed"
            };
            let worker = self.answer(token, &receipt, state, &prompt).await;
            (receipt, worker)
        }))
        .await;
        let worker = responses[0].1;
        assert!(responses.iter().all(|(_, id)| *id == worker));
        let ids: HashSet<_> = responses.iter().map(|(r, _)| &r["threadId"]).collect();
        assert_eq!(ids.len(), 4);
        (responses.into_iter().map(|(r, _)| r).collect(), worker)
    }
}

#[tokio::test]
async fn four_simultaneous_chats_keep_their_replies_and_native_history_after_restart() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = Server::boot(tmp.path()).await;
    let account = server.account("Primary").await;
    let token = server.grant("client", &account).await;
    // The peer waits for all four prompts in one process before finishing
    // any, mixes early and late deltas, and completes in reverse order.
    let (first, worker) = server.batch(&token, &account, "seed", &[]).await;
    // An unrelated UI update must not invalidate the worker's authority.
    server
        .ok(
            "preferences.set",
            json!({"requestId":"appearance", "key":"theme","value":"dark"}),
        )
        .await;
    let (next, warm) = server.batch(&token, &account, "hot", &first).await;
    assert_eq!(worker, warm);
    server.child.kill().await.unwrap();

    let mut server = Server::boot(tmp.path()).await;
    // The peer loads each label from a different native session file in
    // the first worker's private HOME. Starting fresh or switching IDs fails.
    let (_, cold) = server.batch(&token, &account, "cold", &next).await;
    assert_ne!(worker, cold);
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn losing_a_shared_worker_interrupts_every_live_chat_without_replaying_prompts() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = Server::boot(tmp.path()).await;
    let account = server.account("Primary").await;
    let (first, worker) = server.batch(&server.owner, &account, "seed", &[]).await;
    let (interrupted, lost) = server.batch(&server.owner, &account, "crash", &first).await;
    assert_eq!(worker, lost);
    // All four partial answers survived the worker exit. Only an explicit
    // new request may open a fresh process and resume these native threads.
    let (_, cold) = server
        .batch(&server.owner, &account, "cold", &interrupted)
        .await;
    assert_ne!(worker, cold);
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn cancelling_one_acknowledged_turn_leaves_its_neighbour_running() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = Server::boot(tmp.path()).await;
    let account = server.account("Primary").await;
    let start = |label: &str| {
        server.ok(
            "thread.start",
            json!({
                "requestId":label,"accountId":account,"prompt":format!("pause {label}")
            }),
        )
    };
    let (first, second) = tokio::join!(start("alpha"), start("beta"));
    let (a, b) = tokio::join!(
        server.answer(&server.owner, &first, "running", "pause alpha"),
        server.answer(&server.owner, &second, "running", "pause beta")
    );
    assert_eq!(a, b);
    server
        .ok(
            "turn.cancel",
            json!({
                "requestId":"cancel","threadId":first["threadId"],"turnId":first["turnId"]
            }),
        )
        .await;
    assert_eq!(
        server
            .answer(&server.owner, &first, "cancelled", "pause alpha")
            .await,
        a
    );
    // Only an interrupt targeting alpha releases beta's completion.
    assert_eq!(
        server
            .answer(&server.owner, &second, "completed", "pause beta")
            .await,
        b
    );
    // The cancelled route may retire the group. A later request can resume
    // on a fresh process, but must still use beta's native conversation.
    let next = server
        .ok(
            "turn.start",
            json!({
                "requestId":"more","threadId":second["threadId"],"prompt":"continue beta"
            }),
        )
        .await;
    server
        .answer(&server.owner, &next, "completed", "continue beta")
        .await;
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn lowering_access_exits_the_shared_project_without_interrupting_its_live_reader() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = Server::boot(tmp.path()).await;
    let owner = server.owner.as_str();
    let account = server.account("Primary").await;
    let project = server.project(tmp.path(), "project").await;
    let file = tmp.path().join("project/sample.txt");
    fs::write(&file, "private-project-content").unwrap();
    let start = |request: &str, prompt: &str| {
        server.ok(
            "thread.start",
            json!({
                "requestId":request, "prompt":prompt, "accountId":account,
                "projectId":project,"access":"read"
            }),
        )
    };
    // Alpha owns the original process home. Beta remains live in it.
    let first = start("first", "source alpha").await;
    let worker = server
        .answer(owner, &first, "completed", "source alpha")
        .await;
    let reader = start("reader", "hold beta").await;
    assert_eq!(
        server.answer(owner, &reader, "running", "hold beta").await,
        worker
    );
    let lower = server
        .ok(
            "turn.start",
            json!({
                "threadId":first["threadId"],"expectedHeadTurnId":first["turnId"],
                "requestId":"lower","prompt":"lower alpha","access":"none"
            }),
        )
        .await;
    let separate = server
        .answer(owner, &lower, "completed", "lower alpha")
        .await;
    assert_ne!(worker, separate);
    let again = server
        .ok(
            "turn.start",
            json!({
                "threadId":first["threadId"],"expectedHeadTurnId":lower["turnId"],
                "requestId":"again","prompt":"again alpha"
            }),
        )
        .await;
    assert_eq!(
        server
            .answer(owner, &again, "completed", "again alpha")
            .await,
        separate
    );
    // Only the unmodified sibling should still be able to read the new
    // contents of this file. Its callback happens after the downgrade.
    fs::write(&file, "still-authorized").unwrap();
    server
        .ok(
            "turn.steer",
            json!({
                "threadId":reader["threadId"],"turnId":reader["turnId"],
                "requestId":"release","prompt":"release"
            }),
        )
        .await;
    assert_eq!(
        server
            .answer(owner, &reader, "completed", "hold beta")
            .await,
        worker
    );
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn different_callers_accounts_models_efforts_and_projects_never_share() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = Server::boot(tmp.path()).await;
    let primary = server.account("Primary").await;
    let second = server.account("Second").await;
    let left = server.grant("left", &primary).await;
    let right = server.grant("right", &primary).await;
    let east = server.project(tmp.path(), "east").await;
    let west = server.project(tmp.path(), "west").await;
    let owner = server.owner.as_str();
    let cases = [
        (owner, "probe base", json!({})),
        (owner, "probe account", json!({"accountId":second})),
        (owner, "probe model", json!({"model":"other"})),
        (owner, "probe effort", json!({"effort":"low"})),
        (&left, "probe first", json!({})),
        (&right, "probe second", json!({})),
        (owner, "probe folder", json!({"projectId":east})),
        (owner, "probe elsewhere", json!({"projectId":west})),
        (
            owner,
            "read east",
            json!({"projectId":east,"access":"read"}),
        ),
        (
            owner,
            "read west",
            json!({"projectId":west,"access":"read"}),
        ),
    ];
    let runs = cases.into_iter().map(|(token, prompt, extra)| {
        let mut params = json!({
            "requestId":prompt.replace(' ',"-"), "accountId":primary,"prompt":prompt,
            "model":"sample","effort":"high"
        });
        params
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let s = &server;
        async move {
            let receipt = s.ok_as(token, "thread.start", params).await;
            let worker = s.answer(token, &receipt, "completed", prompt).await;
            (receipt, worker)
        }
    });
    let results = join_all(runs).await;
    let workers: HashSet<_> = results.iter().map(|(_, id)| id).collect();
    assert_eq!(workers.len(), results.len());
    server
        .reject_as(
            &left,
            "thread.read",
            json!({"threadId":results[1].0["threadId"]}),
            "forbidden",
        )
        .await;
    server
        .reject(
            "thread.start",
            json!({
                "requestId":"probe-base","accountId":primary,"prompt":"changed"
            }),
            "request_conflict",
        )
        .await;
    server.child.kill().await.unwrap();
}
