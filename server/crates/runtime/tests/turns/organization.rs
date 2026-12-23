//! An organizer can change presentation without running or approving a turn.

use super::{Kind, Runtime, fake_account, offline, register, scoped_conversations, until};
use serde_json::{Value, json};

#[tokio::test]
async fn organization_follows_the_exact_account_and_project_pair() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let chats = scoped_conversations(&runtime, &owner, &project["projectId"]).await;
    for (index, chat) in chats.iter().enumerate() {
        let grant = runtime
            .call(
                &owner,
                "client.issue",
                json!({
                    "requestId":format!("organizer-{index}"), "scopes":["read","organize"],
                    "accountId":chat.start["accountId"], "projectId":chat.start["projectId"]
                }),
            )
            .await
            .unwrap();
        let token = grant["token"].as_str().unwrap();
        let id = &chat.receipt["threadId"];
        for other in &chats {
            let target = &other.receipt["threadId"];
            if target != id {
                let err = runtime
                    .call(
                        token,
                        "thread.update",
                        json!({
                            "requestId":"other","threadId":target,"title":"Hidden"
                        }),
                    )
                    .await
                    .unwrap_err();
                assert_eq!(err.kind, Kind::Forbidden);
            }
        }
        let update = json!({"requestId":"archive","threadId":id,"archived":true});
        runtime.call(token, "thread.update", update).await.unwrap();
        let list = runtime.call(token, "thread.list", json!({})).await.unwrap();
        assert_eq!(list["threads"], json!([]));
        let all = runtime
            .call(token, "thread.list", json!({"includeArchived":true}))
            .await
            .unwrap();
        assert_eq!(all["threads"].as_array().unwrap().len(), 1);
        assert_eq!(all["threads"][0]["threadId"], *id);
        assert_eq!(all["threads"][0]["archived"], true);
        runtime
            .call(
                token,
                "thread.update",
                json!({
                    "requestId":"restore","threadId":id,"archived":false
                }),
            )
            .await
            .unwrap();
        assert_eq!(
            runtime.call(token, "thread.list", json!({})).await.unwrap()["threads"][0]["threadId"],
            *id
        );
    }
    control.shutdown().await;
}

#[tokio::test]
async fn renaming_and_pinning_preserve_an_approval_and_survive_the_next_turn_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let account = fake_account(&runtime, &owner, "Provider").await;
    let mut events = runtime.subscribe(&owner).await.unwrap();
    let start = json!({"requestId":"start","accountId":account,"projectId":project["projectId"],
        "access":"edit","prompt":"ask"});
    let first = runtime
        .call(&owner, "thread.start", start.clone())
        .await
        .unwrap();
    let pending = until(&runtime, &owner, &mut events, &first, "waiting").await;
    let id = &first["threadId"];
    let read = json!({"threadId":id});
    let update =
        json!({"requestId":"caption","threadId":id,"pinned":true,"title":"Fix the parser"});
    let grant = runtime.call(&owner, "client.issue", json!({
        "requestId":"organizer","scopes":["read","organize"],"projectId":project["projectId"]
    })).await.unwrap();
    let token = grant["token"].as_str().unwrap();
    let runner = runtime
        .call(
            &owner,
            "client.issue",
            json!({
                "requestId":"runner","scopes":["read","run"]
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        runtime
            .call(
                runner["token"].as_str().unwrap(),
                "thread.update",
                update.clone()
            )
            .await
            .unwrap_err()
            .kind,
        Kind::Forbidden
    );
    let respond = json!({"requestId":"answer","threadId":id,"turnId":first["turnId"],
        "approvalId":pending["pending"][0]["approvalId"],"decision":"deny"});
    let follow = json!({"requestId":"continue","threadId":id,"prompt":"next"});
    for (method, params) in [
        ("thread.start", start),
        ("approval.respond", respond.clone()),
        ("turn.start", follow.clone()),
        (
            "turn.cancel",
            json!({"requestId":"cancel","threadId":id,"turnId":first["turnId"]}),
        ),
        (
            "preferences.set",
            json!({"requestId":"setting","key":"theme","value":"dark"}),
        ),
        (
            "file.read",
            json!({"projectId":project["projectId"],"path":"sample.txt"}),
        ),
    ] {
        assert_eq!(
            runtime.call(token, method, params).await.unwrap_err().kind,
            Kind::Forbidden,
            "{method}"
        );
    }
    reject_invalid_updates(&runtime, token, id).await;
    assert_eq!(
        runtime
            .call(token, "thread.read", read.clone())
            .await
            .unwrap(),
        pending
    );
    let result = runtime
        .call(token, "thread.update", update.clone())
        .await
        .unwrap();
    assert_eq!(result, json!({"ok":true}));
    let changed = runtime
        .call(token, "thread.read", read.clone())
        .await
        .unwrap();
    let mut expected = pending["thread"].clone();
    expected["title"] = json!("Fix the parser");
    expected["pinned"] = json!(true);
    assert_eq!(changed["thread"], expected);
    assert_eq!(changed["pending"], pending["pending"]);
    assert_eq!(
        runtime.call(token, "thread.list", json!({})).await.unwrap()["threads"][0],
        expected
    );
    let conflict = runtime
        .call(
            token,
            "thread.update",
            json!({
                "requestId":"caption","threadId":id,"pinned":false
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(conflict.code, "request_conflict");
    runtime
        .call(&owner, "approval.respond", respond)
        .await
        .unwrap();
    until(&runtime, &owner, &mut events, &first, "completed").await;
    let next = runtime.call(&owner, "turn.start", follow).await.unwrap();
    until(&runtime, &owner, &mut events, &next, "completed").await;
    runtime
        .call(
            token,
            "thread.update",
            json!({
                "requestId":"unpin","threadId":id,"pinned":false
            }),
        )
        .await
        .unwrap();
    control.shutdown().await;
    drop(runtime);
    let (runtime, _, control) = offline(root.path()).await;
    assert_eq!(
        runtime.call(token, "thread.update", update).await.unwrap(),
        result
    );
    let reopened = runtime.call(token, "thread.read", read).await.unwrap();
    assert_eq!(reopened["thread"]["title"], expected["title"]);
    assert_eq!(reopened["thread"]["pinned"], false);
    assert_eq!(reopened["thread"]["turnId"], next["turnId"]);
    control.shutdown().await;
}

async fn reject_invalid_updates(runtime: &Runtime, token: &str, id: &Value) {
    for title in [
        "",
        " ",
        " trailing ",
        "a\nb",
        "a\u{202e}b",
        &"é".repeat(101),
    ] {
        let err = runtime
            .call(
                token,
                "thread.update",
                json!({
                    "requestId":"caption","threadId":id,"pinned":true,"title":title
                }),
            )
            .await
            .unwrap_err();
        assert_eq!(err.kind, Kind::Invalid);
    }
    for field in [
        None,
        Some("projectId"),
        Some("accountId"),
        Some("access"),
        Some("ownerId"),
    ] {
        let mut params = json!({"requestId":"caption","threadId":id});
        if let Some(key) = field {
            params["pinned"] = json!(true);
            params[key] = json!("other");
        }
        assert_eq!(
            runtime
                .call(token, "thread.update", params)
                .await
                .unwrap_err()
                .kind,
            Kind::Invalid
        );
    }
}
