//! Drive a real encrypted server and a network-disabled scripted peer. The
//! peer counts prompt deliveries independently of the server's receipts.
#[path = "support/agents.rs"]
mod agents;
#[path = "support/json.rs"]
mod requests;
mod support;

use futures_util::TryStreamExt;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use support::Server;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, Lines},
    time::{sleep, timeout},
};
use tokio_util::io::StreamReader;

const LIMIT: Duration = Duration::from_secs(15);

fn assert_public(view: &Value) {
    let raw = view.to_string();
    for marker in [
        "local-synthetic-test-key",
        "changed-fixture-key",
        "private provider error",
        "sample-codex-thread",
        "native-turn",
    ] {
        assert!(!raw.contains(marker), "private worker data escaped");
    }
}

fn available() -> bool {
    let has = |paths: &[&str]| paths.iter().any(|path| Path::new(path).is_file());
    let sandbox = (cfg!(target_os = "macos") && has(&["/usr/bin/sandbox-exec"]))
        || (cfg!(target_os = "linux") && has(&["/usr/bin/bwrap", "/bin/bwrap"]));
    if sandbox && has(&["/usr/bin/node", "/bin/node", "/opt/homebrew/bin/node"]) {
        return true;
    }
    eprintln!("Skipping recovery test. Requires Node and sandbox-exec or Bubblewrap.");
    false
}

async fn boot(root: &Path) -> Server {
    let mut cmd = Server::command(&root.join("state"));
    cmd.env("HOME", root)
        .args(["--port", "0", "--codex"])
        .arg(agents::fixture("codex.mjs"));
    Server::spawn(cmd, "disposable recovery fixture", LIMIT).await
}

async fn hint(lines: &mut Lines<impl AsyncBufRead + Unpin>, event: &str) {
    let name = lines.next_line().await.unwrap().unwrap();
    assert_eq!(name.strip_prefix("event:").unwrap().trim(), event);
    let payload = lines.next_line().await.unwrap().unwrap();
    assert_eq!(payload.strip_prefix("data:").unwrap().trim(), "{}");
    assert_eq!(lines.next_line().await.unwrap().unwrap(), "");
}

impl Server {
    async fn checked(&self, method: &str, params: Value) -> Value {
        let response = self.ok(method, params).await;
        assert_public(&response);
        response
    }

    async fn seed(&self, root: &Path, project: Option<&Path>) -> (Value, PathBuf) {
        let account = self
            .checked(
                "account.save",
                json!({
                    "requestId":"fixture", "name":"Test", "agent":"codex", "auth":"apiKey",
                    "credential":"local-synthetic-test-key"
                }),
            )
            .await;
        let mut request = json!({
            "requestId":"first", "accountId":account["accountId"], "prompt":"recover-seed"
        });
        if let Some(path) = project {
            fs::create_dir(path).unwrap();
            let registered = self
                .checked(
                    "project.register",
                    json!({
                        "requestId":"register", "path":path, "trusted":true
                    }),
                )
                .await;
            request["projectId"] = registered["projectId"].clone();
            request["access"] = json!("edit");
        }
        let thread = self.checked("thread.start", request).await;
        let state = self.state(&thread, "completed").await;
        assert_eq!(state["entries"][1]["text"], "ready");
        let access = if project.is_some() { "edit" } else { "none" };
        assert_eq!(state["thread"]["access"], access);
        let home = root
            .join("state/workers")
            .join(thread["threadId"].as_str().unwrap())
            .join(access)
            .join("home");
        (state["thread"].clone(), home)
    }

    async fn state(&self, receipt: &Value, target: &str) -> Value {
        let read = json!({"threadId":receipt["threadId"],"limit":1});
        timeout(LIMIT, async {
            loop {
                let view = self.checked("thread.read", read.clone()).await;
                assert_eq!(view["thread"]["turnId"], receipt["turnId"]);
                let status = view["thread"]["status"].as_str().unwrap();
                if status == target {
                    return view;
                }
                assert!(
                    matches!(status, "running" | "waiting"),
                    "wanted {target}, got {status} with {:?}",
                    view["turns"][0]["error"]
                );
                sleep(Duration::from_millis(15)).await;
            }
        })
        .await
        .expect("worker did not reach expected state")
    }

    // Read the startup hint, then leave the stream open without consuming
    // further events. An independent client can refresh the committed view.
    async fn events(&self) -> Lines<impl AsyncBufRead + Unpin> {
        let bytes = self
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
        let mut lines = StreamReader::new(bytes).lines();
        hint(&mut lines, "ready").await;
        lines
    }

    async fn recover_once(&self, head: &Value) {
        let request = json!({
            "threadId":head["threadId"], "expectedHeadTurnId":head["turnId"],
            "requestId":"first-recovery", "prompt":"recover-next"
        });
        let (next, duplicate) = tokio::join!(
            self.checked("turn.start", request.clone()),
            self.checked("turn.start", request.clone())
        );
        assert_eq!(next, duplicate);
        let done = self.state(&next, "completed").await;
        assert_eq!(done["pending"], json!([]));
        assert_eq!(done["entries"].as_array().unwrap().len(), 2);
        assert_eq!(done["entries"][0]["text"], "recover-next");
        assert_eq!(done["entries"][1]["text"], "continued");
        assert_eq!(self.checked("turn.start", request).await, next);
    }
}

#[tokio::test]
async fn an_unread_stream_cannot_block_followups_or_bypass_the_next_policy_check() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = boot(tmp.path()).await;
    let (seed, home) = server.seed(tmp.path(), None).await;
    let id = &seed["threadId"];
    let slow = server.events().await;
    let request = json!({"requestId":"burst","threadId":id,"prompt":"recover-stream"});
    let burst = server.checked("turn.start", request.clone()).await;
    server.state(&burst, "completed").await;
    drop(slow);

    let mut reconnected = server.events().await;
    assert_eq!(server.checked("turn.start", request).await, burst);
    let view = server.state(&burst, "completed").await;
    assert_eq!(view["entries"][1]["text"], "x".repeat(320));
    fs::write(home.join("missing-session"), "").unwrap();
    let rejected = server
        .checked(
            "turn.start",
            json!({
                "threadId":id,"requestId":"rejected","prompt":"must not be sent"
            }),
        )
        .await;
    let failed = server.state(&rejected, "failed").await;
    hint(&mut reconnected, "changed").await;
    drop(reconnected);
    assert_eq!(failed["turns"][0]["error"], "resume_unavailable");
    assert_eq!(
        fs::read_to_string(home.join("resume-attempts")).unwrap(),
        "thread/settings/update\n"
    );
    fs::remove_file(home.join("missing-session")).unwrap();
    server.recover_once(&rejected).await;
    assert_eq!(
        fs::read_to_string(home.join("deliveries")).unwrap(),
        "1 seed\n2 stream\n1 next\n"
    );
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn an_idle_worker_cannot_keep_using_a_replaced_key() {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = boot(tmp.path()).await;
    let (seed, home) = server.seed(tmp.path(), None).await;
    let id = &seed["threadId"];
    let rotate = |request: &str, credential: &str| {
        json!({
            "requestId":request, "agent":"codex", "name":"Test", "auth":"apiKey",
            "accountId":seed["accountId"], "credential":credential
        })
    };
    let expired = rotate("expired", "expired-local-synthetic-test-key");
    let saved = server.checked("account.save", expired.clone()).await;
    let request = json!({"requestId":"denied","threadId":id,"prompt":"recover-denied"});
    let attempt = server.checked("turn.start", request.clone()).await;
    let failed = server.state(&attempt, "failed").await;
    assert_eq!(failed["turns"][0]["error"], "reauth_required");
    assert_eq!(failed["entries"].as_array().unwrap().len(), 1);
    assert_eq!(server.checked("turn.start", request).await, attempt);

    let replacement = rotate("replacement", "changed-fixture-key");
    let current = server.checked("account.save", replacement.clone()).await;
    server.recover_once(&attempt).await;
    // Replaying either receipt must neither restore an old credential nor
    // evict the newly authenticated worker.
    assert_eq!(server.checked("account.save", expired).await, saved);
    assert_eq!(server.checked("account.save", replacement).await, current);
    let redact = json!({"requestId":"redact","threadId":id,"prompt":"recover-redact"});
    let last = server.checked("turn.start", redact).await;
    let done = server.state(&last, "completed").await;
    assert_eq!(done["entries"][1]["text"], "before [redacted] after");
    assert_eq!(
        fs::read_to_string(home.join("deliveries")).unwrap(),
        "1 seed\n0 rejected\n0 rotated\n1 next\n2 redact\n"
    );
    server.child.kill().await.unwrap();
    let mut restarted = boot(tmp.path()).await;
    let history = restarted
        .checked("thread.read", json!({"threadId":id}))
        .await;
    restarted.checked("account.list", json!({})).await;
    assert_eq!(history["turns"].as_array().unwrap().len(), 4);
    restarted.child.kill().await.unwrap();
}

#[tokio::test]
async fn an_idle_worker_exit_resumes_on_the_first_send() {
    use std::{
        io::{ErrorKind, Read},
        os::unix::fs::OpenOptionsExt,
    };
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let mut server = boot(tmp.path()).await;
    let (seed, home) = server.seed(tmp.path(), None).await;
    let id = &seed["threadId"];

    // Observe the peer's exit by EOF on a private FIFO. No PID lookup or
    // signals across sandbox boundaries, even under Linux PID namespaces.
    let lease = home.join("lease");
    let created = tokio::process::Command::new("/usr/bin/mkfifo")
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
    let idle = server
        .checked(
            "turn.start",
            json!({
                "threadId":id, "requestId":"second", "prompt":"recover-idle"
            }),
        )
        .await;
    let before = server.state(&idle, "completed").await;
    assert_eq!(
        reader.read(&mut [0]).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    fs::write(home.join("disconnect"), "").unwrap();
    timeout(LIMIT, async {
        loop {
            match reader.read(&mut [0]) {
                Ok(0) => break,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    sleep(Duration::from_millis(20)).await
                }
                other => panic!("unexpected lease read: {other:?}"),
            }
        }
    })
    .await
    .expect("the idle peer stayed alive");
    assert_eq!(
        server.state(&idle, "completed").await["entries"],
        before["entries"]
    );
    server.recover_once(&idle).await;
    assert_eq!(
        fs::read_to_string(home.join("deliveries")).unwrap(),
        "1 seed\n2 idle\n1 next\n"
    );
    server.child.kill().await.unwrap();
}

async fn crash_during_tool(approved: bool) {
    if !available() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let project = root.join("checkout");
    let mut server = boot(root).await;
    let (seed, home) = server.seed(root, Some(&project)).await;
    let id = &seed["threadId"];
    let request = json!({
        "requestId":"operation","threadId":id,
        "prompt":if approved { "recover-write" } else { "recover-pending" }
    });
    let observer = server.events().await;
    let turn = server.checked("turn.start", request.clone()).await;
    let waiting = server.state(&turn, "waiting").await;
    drop(observer);
    // Disconnecting a client does not withdraw or replace the decision.
    // Only loss of the worker below should abandon an outstanding action.
    let reconnected = server.events().await;
    assert_eq!(
        server.state(&turn, "waiting").await["pending"],
        waiting["pending"]
    );
    drop(reconnected);
    let pending = &waiting["pending"][0];
    assert_eq!(pending["action"]["changes"][0]["path"], "recovery.txt");
    let decision = json!({
        "requestId":"decision", "threadId":id, "turnId":turn["turnId"],
        "approvalId":pending["approvalId"], "decision":"allowOnce"
    });
    if approved {
        server.checked("approval.respond", decision.clone()).await;
    } else {
        fs::write(home.join("disconnect"), "").unwrap();
    }
    let lost = server.state(&turn, "interrupted").await;
    assert_eq!(lost["entries"][1]["text"], "before the crash");
    assert_eq!(lost["pending"], json!([]));
    assert_eq!(server.checked("turn.start", request.clone()).await, turn);
    let file = project.join("recovery.txt");
    if approved {
        assert_eq!(fs::read_to_string(&file).unwrap(), "written once\n");
        // A duplicate receipt must not recreate a file removed by the user.
        fs::remove_file(&file).unwrap();
        server.child.kill().await.unwrap();
        server = boot(root).await;
        assert_eq!(
            server.checked("approval.respond", decision).await["ok"],
            true
        );
        assert_eq!(server.checked("turn.start", request).await, turn);
        assert_eq!(
            server.state(&turn, "interrupted").await["entries"],
            lost["entries"]
        );
    } else {
        server
            .reject("approval.respond", decision, "stale_approval")
            .await;
    }
    server.recover_once(&turn).await;
    let trace = fs::read_to_string(home.join("deliveries")).unwrap();
    assert!(!file.exists());
    if approved {
        assert_eq!(trace, "1 seed\n2 write\n2 committed\n1 next\n");
    } else {
        assert_eq!(trace, "1 seed\n2 pending\n1 next\n");
    }
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn a_worker_lost_during_approval_withdraws_the_action() {
    crash_during_tool(false).await;
}

#[tokio::test]
async fn a_worker_lost_after_an_approved_write_never_replays_it_on_restart() {
    crash_during_tool(true).await;
}
