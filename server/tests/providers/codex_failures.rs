//! Network-free Codex turns across the public HTTP API, SSE and a process restart.
use super::{SAMPLE, Server, prerequisites, text};
use serde_json::{Value, json};
use std::{fs, path::Path};

async fn setup(root: &Path, credential: &str) -> (Server, Value) {
    let checkout = root.join("checkout");
    fs::create_dir(&checkout).unwrap();
    let server = Server::boot(&root.join("state")).await;
    let project = server
        .ok(
            "project.register",
            json!({"path": checkout, "trusted": true}),
        )
        .await;
    let account = server
        .ok(
            "account.save",
            json!({
                "name": "Fixture", "agent": "codex", "credential": credential
            }),
        )
        .await;
    let start = json!({
        "projectId": project["projectId"],
        "agent": "codex",
        "accountId": account["accountId"],
        "access": "read",
        "prompt": "seed"
    });
    (server, start)
}

async fn history(server: &Server, receipt: &Value) -> Value {
    server
        .ok(
            "thread.read",
            json!({"threadId": receipt["threadId"], "limit": 2}),
        )
        .await
}

fn attempts(profile: &Path, receipt: &Value) -> String {
    let home = profile
        .join("workers")
        .join(receipt["threadId"].as_str().unwrap());
    fs::read_to_string(home.join("retry-attempts")).unwrap()
}

#[tokio::test]
async fn codex_failures_retain_history_and_retry_only_on_explicit_request() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let profile = root.path().join("state");
    let (mut server, start) = setup(root.path(), SAMPLE).await;
    let mut saved = Vec::new();
    for (case, code) in [
        ("expired", Some("reauth_required")),
        ("signed-out", Some("reauth_required")),
        ("usage", Some("usage_limit")),
        ("rate", Some("rate_limited")),
        ("http", Some("rate_limited")),
        ("unknown", Some("worker_failed")),
        ("stale", Some("worker_failed")),
        ("timeout", Some("timeout")),
        ("interrupted", None),
    ] {
        let receipt = server.ok("thread.start", start.clone()).await;
        let first = server.until(&receipt, "completed").await;
        assert_eq!(text(&first), "seed");
        let prompt = format!("failure-{case}");
        let failed = server.next(&receipt, &prompt).await;
        let status = if code.is_some() {
            "failed"
        } else {
            "interrupted"
        };
        let last = server.until(&failed, status).await;
        assert_eq!(last["turns"][0]["error"], json!(code), "{case}");
        assert_eq!(last["pending"], json!([]));
        let partial = matches!(case, "interrupted" | "timeout");
        assert_eq!(text(&last), if partial { "safe partial 🎯 " } else { "" });
        let source = history(&server, &failed).await;
        assert_eq!(
            source["turns"],
            json!([first["turns"][0], last["turns"][0]])
        );
        assert_eq!(
            &source["items"].as_array().unwrap()[..2],
            first["items"].as_array().unwrap()
        );
        assert_eq!(source["items"][2]["text"], prompt);

        let request = json!({
            "requestId": format!("retry-{case}"),
            "threadId": failed["threadId"],
            "turnId": failed["turnId"],
            "expectedHeadTurnId": failed["turnId"]
        });
        let (retry, duplicate) = tokio::join!(
            server.ok("turn.retry", request.clone()),
            server.ok("turn.retry", request.clone()),
        );
        assert_eq!(retry, duplicate);
        assert_ne!(retry["threadId"], failed["threadId"]);
        assert_eq!(retry["origin"]["providerContext"], "fresh");
        assert_eq!(retry["origin"]["inheritedTurns"], 1);
        let recovered = server.until(&retry, "completed").await;
        assert_eq!(text(&recovered), "recovered");
        assert_eq!(recovered["items"][0]["text"], prompt);
        assert_eq!(text(&history(&server, &retry).await), "seedrecovered");
        assert_eq!(attempts(&profile, &retry), "start\n");
        saved.push((request, retry, source));
    }
    let first = &saved[0].1;
    server.reply(first, "failure-transient", "continued").await;

    server.child.kill().await.unwrap();
    let mut restarted = Server::boot(&profile).await;
    let threads = restarted.ok("thread.list", json!({})).await;
    assert_eq!(
        threads["threads"].as_array().unwrap().len(),
        saved.len() * 2
    );
    for (request, retry, source) in saved {
        let original = history(&restarted, &request).await;
        assert_eq!(original["turns"], source["turns"]);
        assert_eq!(original["items"], source["items"]);
        assert_eq!(restarted.ok("turn.retry", request).await, retry);
        assert_eq!(attempts(&profile, &retry), "start\n");
    }
    restarted.child.kill().await.unwrap();
}

#[tokio::test]
async fn codex_login_notification_can_reject_the_account_before_the_first_turn() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let (mut server, start) = setup(root.path(), &format!("expired-{SAMPLE}")).await;
    let id = start["accountId"].clone();
    let receipt = server.ok("thread.start", start).await;
    let result = server.until(&receipt, "failed").await;
    assert_eq!(result["turns"][0]["error"], "reauth_required");
    assert!(text(&result).is_empty());
    server
        .ok(
            "account.save",
            json!({"agent":"codex","name":"Fixture","accountId":id,"credential":SAMPLE}),
        )
        .await;
    let retry = json!({
        "requestId":"after-login","threadId":receipt["threadId"],"turnId":receipt["turnId"],
        "expectedHeadTurnId":receipt["turnId"]
    });
    let success = server.ok("turn.retry", retry.clone()).await;
    assert_eq!(server.ok("turn.retry", retry).await, success);
    assert_eq!(text(&server.until(&success, "completed").await), "seed");
    assert_eq!(
        server.until(&receipt, "failed").await["turns"],
        result["turns"]
    );
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn losing_a_stream_keeps_complete_text_and_discards_the_partial_frame() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let (mut server, start) = setup(root.path(), SAMPLE).await;
    let receipt = server.ok("thread.start", start).await;
    server.until(&receipt, "completed").await;
    let turn = server.next(&receipt, "lost-stream").await;
    let partial = server.until(&turn, "interrupted").await;
    assert_eq!(text(&partial), "kept before disconnect");
    assert!(partial["turns"][0]["error"].is_null());
    assert!(!partial.to_string().contains("private provider error"));
    server.child.kill().await.unwrap();

    let mut server = Server::boot(&root.path().join("state")).await;
    let copy = server.until(&turn, "interrupted").await;
    assert_eq!(copy["items"], partial["items"]);
    server.reply(&turn, "resume-check", "resumed").await;
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn a_rejected_first_login_does_not_strand_the_queue_after_reauthentication() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let (mut server, start) = setup(root.path(), &format!("expired-{SAMPLE}")).await;
    let gate = root.path().join("checkout/hold-login");
    fs::write(&gate, "").unwrap();
    let first = server.ok("thread.start", start.clone()).await;
    let query = json!({"threadId":first["threadId"]});
    let next = server
        .ok(
            "queue.add",
            json!({
                "requestId":"next","threadId":first["threadId"],"turnId":first["turnId"],
                "prompt":"resume-check"
            }),
        )
        .await;
    fs::remove_file(gate).unwrap();
    let failed = server.until(&first, "failed").await;
    assert_eq!(failed["turns"][0]["error"], "reauth_required");
    server.child.kill().await.unwrap();

    let mut server = Server::boot(&root.path().join("state")).await;
    server
        .ok(
            "account.save",
            json!({
                "accountId":start["accountId"],"name":"Fixture","agent":"codex","credential":SAMPLE
            }),
        )
        .await;
    let queue = server.ok("queue.list", query.clone()).await;
    assert_eq!(queue["pausedReason"], "failed");
    assert_eq!(queue["items"][0]["queueId"], next["queueId"]);
    let resume = json!({
        "requestId":"resume","threadId":first["threadId"],"turnId":first["turnId"],
        "queueId":next["queueId"]
    });
    let opened = server.ok("queue.resume", resume.clone()).await;
    assert_eq!(opened, server.ok("queue.resume", resume).await);
    assert_eq!(opened["turnId"], next["queueId"]);
    assert_eq!(text(&server.until(&opened, "completed").await), "fresh");
    let source = history(&server, &opened).await;
    assert_eq!(source["turns"][0], failed["turns"][0]);
    assert_eq!(source["items"].as_array().unwrap().len(), 3);
    assert_eq!(source["items"][1]["text"], "resume-check");
    assert_eq!(server.ok("queue.list", query).await["items"], json!([]));
    server.reply(&opened, "resume-check", "resumed").await;
    server.child.kill().await.unwrap();
}

#[tokio::test]
async fn a_missing_codex_session_never_falls_back_or_replays_a_prompt() {
    if !prerequisites() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let (mut server, start) = setup(root.path(), SAMPLE).await;
    let receipt = server.ok("thread.start", start).await;
    let first = server.until(&receipt, "completed").await;

    let missing = root.path().join("checkout/missing-session");
    fs::write(&missing, "").unwrap();
    let followup = server.next(&receipt, "do not replay").await;
    let failed = server.until(&followup, "failed").await;
    assert_eq!(failed["turns"][0]["error"], "resume_unavailable");
    assert!(text(&failed).is_empty());
    let trace = root
        .path()
        .join("state/workers")
        .join(receipt["threadId"].as_str().unwrap())
        .join("resume-attempts");
    assert_eq!(fs::read_to_string(trace).unwrap(), "thread/resume\n");
    let source = history(&server, &receipt).await;
    assert_eq!(source["turns"][0], first["turns"][0]);
    assert_eq!(source["items"][2]["text"], "do not replay");

    fs::remove_file(missing).unwrap();
    server.reply(&receipt, "resume-check", "resumed").await;
    server.child.kill().await.unwrap();
}
