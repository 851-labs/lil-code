//! A single profile can hold different harnesses and billing methods.
//! Both provider executables here are offline protocol fixtures.

use super::{SAMPLE, Server, StatusCode, Value, json, prerequisites, tempdir, text};

async fn key_account(server: &Server, agent: &str) -> Value {
    server
        .ok(
            "account.save",
            json!({"agent":agent,"name":"Work","auth":"apiKey","credential":SAMPLE}),
        )
        .await["accountId"]
        .clone()
}

async fn defaults(server: &Server, agent: &str, account: &Value, model: &str) {
    for (key, value) in [
        ("defaultAgent", json!(agent)),
        ("defaultAccountId", account.clone()),
        ("defaultModel", json!(model)),
    ] {
        server
            .ok(
                "preferences.set",
                json!({"requestId":format!("{agent}-{key}"),"key":key,"value":value}),
            )
            .await;
    }
}

#[tokio::test]
async fn a_shared_default_cannot_select_api_billing_for_an_unspecified_account() {
    let root = tempdir().unwrap();
    let server = Server::boot(&root.path().join("profile")).await;
    for (agent, model) in [("codex", "test"), ("opencode", "openai/test")] {
        let account = key_account(&server, agent).await;
        defaults(&server, agent, &account, model).await;
        for mut start in [
            json!({}),
            json!({"model":model}),
            json!({"agent":agent,"model":model}),
        ] {
            start["prompt"] = json!("hello");
            let err = server
                .request("thread.start", start, StatusCode::BAD_REQUEST)
                .await;
            assert_eq!(err["error"]["code"], "invalid_params");
        }
    }
    assert_eq!(
        server.ok("thread.list", json!({})).await["threads"],
        json!([])
    );
}

#[tokio::test]
async fn mixed_histories_keep_their_account_and_provider_after_restart_and_default_changes() {
    if !prerequisites() {
        return;
    }
    let root = tempdir().unwrap();
    let profile = root.path().join("profile");
    let mut server = Server::boot(&profile).await;
    let grant = server.ok("client.issue", json!({"scopes":["read"]})).await;
    let reader = grant["token"].as_str().unwrap();
    let codex = key_account(&server, "codex").await;
    let opencode = key_account(&server, "opencode").await;
    let native = server
        .ok(
            "account.save",
            json!({
                "name":"Subscription","agent":"codex","auth":"subscription"
            }),
        )
        .await;

    // Both harnesses have a "Work" account. Codex also has a subscription.
    defaults(&server, "opencode", &opencode, "openai/test").await;
    let mismatched = server
        .request(
            "thread.start",
            json!({
                "agent":"opencode","accountId":codex,"prompt":"hello"
            }),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(mismatched["error"]["code"], "account_mismatch");
    let unbound = server
        .request(
            "thread.start",
            json!({
                "agent":"codex","accountId":native["accountId"],"prompt":"hello"
            }),
            StatusCode::CONFLICT,
        )
        .await;
    assert_eq!(unbound["error"]["code"], "reauth_required");

    let start = json!({"requestId":"first","accountId":codex,"prompt":"hello"});
    let first = server.ok("thread.start", start.clone()).await;
    let one = server.until_as(reader, &first, "completed").await;
    assert_eq!(text(&one), "hello");
    assert!(one["thread"]["model"].is_null());
    defaults(&server, "codex", &codex, "test").await;
    let second = server
        .ok(
            "thread.start",
            json!({
                "agent":"opencode","accountId":opencode,"model":"openai/test","prompt":"hello"
            }),
        )
        .await;
    let two = server.until_as(reader, &second, "completed").await;
    assert_eq!(text(&two), "echo: hello");
    assert_eq!(two["thread"]["model"], "openai/test");
    server.child.kill().await.unwrap();

    let mut server = Server::boot(&profile).await;
    let summaries = server
        .request_as(reader, "thread.list", json!({}), StatusCode::OK)
        .await;
    let threads = summaries["threads"].as_array().unwrap();
    assert_eq!(threads.len(), 2);
    assert!(threads.contains(&one["thread"]) && threads.contains(&two["thread"]));
    assert_eq!(server.ok("thread.start", start).await, first);
    for (receipt, agent, account, other) in [
        (&second, "opencode", &opencode, &codex),
        (&first, "codex", &codex, &opencode),
    ] {
        let follow = json!({
            "threadId":receipt["threadId"],"expectedHeadTurnId":receipt["turnId"],
            "prompt":"resume-check","access":"none"
        });
        for (key, value) in [("accountId", other.clone()), ("agent", json!("claude"))] {
            let mut replacement = follow.clone();
            replacement[key] = value;
            server
                .request("turn.start", replacement, StatusCode::BAD_REQUEST)
                .await;
        }
        let client = server
            .ok(
                "client.issue",
                json!({
                    "accountId":other,"scopes":["read","run"]
                }),
            )
            .await;
        for token in [reader, client["token"].as_str().unwrap()] {
            server
                .request_as(token, "turn.start", follow.clone(), StatusCode::FORBIDDEN)
                .await;
        }
        let next = server.ok("turn.start", follow).await;
        let result = server.until_as(reader, &next, "completed").await;
        assert_eq!(text(&result), "resumed");
        let thread = &result["thread"];
        assert_eq!(thread["threadId"], receipt["threadId"]);
        assert_eq!(thread["accountId"], *account);
        assert_eq!(thread["agent"], agent);
        assert_eq!(thread["access"], "none");
    }

    // Removing one account never moves its chat to the other account with
    // the same name. Its history is still readable after a restart.
    server
        .ok("account.remove", json!({"accountId":opencode}))
        .await;
    server.child.kill().await.unwrap();
    let server = Server::boot(&profile).await;
    let read = json!({"threadId":second["threadId"]});
    let history = server
        .request_as(reader, "thread.read", read.clone(), StatusCode::OK)
        .await;
    assert_eq!(history["thread"]["accountId"], opencode);
    assert_eq!(history["thread"]["agent"], "opencode");
    assert_eq!(history["turns"].as_array().unwrap().len(), 2);
    server
        .request(
            "turn.start",
            json!({
                "threadId":second["threadId"],"prompt":"hello"
            }),
            StatusCode::NOT_FOUND,
        )
        .await;
    assert_eq!(
        server
            .request_as(reader, "thread.read", read, StatusCode::OK)
            .await,
        history
    );
    assert_eq!(
        server.reply(&first, "resume-check", "resumed").await["thread"]["accountId"],
        codex
    );
}
