use super::{
    LIMIT, Value, fake_account, json, offline, register, scoped_conversations, timeout, until,
};
use std::collections::BTreeSet;

#[tokio::test]
async fn live_snapshot_and_replay_partition_the_text_even_during_concurrent_writes() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let mut progress = super::follow(&runtime, &owner).await;
    let receipt = runtime
        .call(
            &owner,
            "thread.start",
            json!({
                "requestId":"start","prompt":"stream 8192 128 4"
            }),
        )
        .await
        .unwrap();
    let read = json!({"threadId":receipt["threadId"]});
    let writer = async {
        for i in 0..12 {
            let update = json!({
                "requestId":format!("rename-{i}"),
                "threadId":receipt["threadId"],
                "title":format!("Revision {i}")
            });
            runtime.call(&owner, "thread.update", update).await.unwrap();
        }
    };
    let reader = async {
        let mut reads = Vec::new();
        for _ in 0..12 {
            reads.push(
                runtime
                    .call(&owner, "thread.read", read.clone())
                    .await
                    .unwrap(),
            );
            tokio::time::sleep(std::time::Duration::from_millis(3)).await;
        }
        reads
    };
    let ((), reads) = tokio::join!(writer, reader);
    let done = until(&runtime, &owner, &mut progress, &receipt, "completed").await;
    let final_text = done["entries"][1]["text"].as_str().unwrap();
    assert_eq!(final_text.len(), 8192);
    for snapshot in reads {
        let mut text = snapshot["entries"][1]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut thread = snapshot["thread"].clone();
        let mut cursor = snapshot["cursor"].as_str().unwrap().to_owned();
        let mut changes = runtime.changes(&owner, &cursor).await.unwrap();
        while cursor != done["cursor"] {
            let frame = timeout(LIMIT, changes.next()).await.unwrap().unwrap();
            let event: Value = serde_json::from_str(&frame.data).unwrap();
            match frame.name {
                "thread" => thread = event["thread"].clone(),
                "text" => {
                    assert_eq!(event["offset"], text.len());
                    text.push_str(event["text"].as_str().unwrap());
                }
                "turn" => {}
                other => panic!("unexpected {other}"),
            }
            if let Some(id) = frame.id {
                cursor = id;
            }
        }
        assert_eq!(text, final_text);
        assert_eq!(thread, done["thread"]);
    }
    control.shutdown().await;
}

#[tokio::test]
async fn project_and_account_grants_filter_all_changes_including_clears_and_removals() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let project = register(&runtime, &owner, &root.path().join("project"), true).await;
    let project = &project["projectId"];
    let chats = scoped_conversations(&runtime, &owner, project).await;
    let cursor = runtime
        .call(&owner, "workspace.read", json!({}))
        .await
        .unwrap()["cursor"]
        .clone();
    let folder = root.path().join("other");
    std::fs::create_dir(&folder).unwrap();
    runtime
        .call(
            &owner,
            "project.register",
            json!({"requestId":"other","path":folder}),
        )
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "project.update",
            json!({"requestId":"rename","projectId":project,"name":"Original"}),
        )
        .await
        .unwrap();
    let project_reader = runtime
        .call(
            &owner,
            "client.issue",
            json!({
                "requestId":"project-reader","projectId":project,"scopes":["read"]
            }),
        )
        .await
        .unwrap();
    let removed = fake_account(&runtime, &owner, "temporary").await;
    runtime
        .call(
            &owner,
            "account.remove",
            json!({"requestId":"delete","accountId":removed}),
        )
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "section.create",
            json!({"requestId":"section","name":"Private"}),
        )
        .await
        .unwrap();
    let mut progress = super::follow(&runtime, &owner).await;
    for (i, chat) in chats.iter().enumerate() {
        let id = &chat.receipt["threadId"];
        for prompt in ["entries", "ask"] {
            let receipt = runtime
                .call(
                    &owner,
                    "turn.start",
                    json!({
                        "requestId":format!("{prompt}-{i}"),"threadId":id,"prompt":prompt
                    }),
                )
                .await
                .unwrap();
            let pending = until(&runtime, &owner, &mut progress, &receipt, "waiting").await;
            let mut input = json!({
                "requestId":format!("respond-{prompt}-{i}"),
                "threadId":id, "turnId":receipt["turnId"]
            });
            let method = if prompt == "entries" {
                input["questionId"] = pending["question"]["questionId"].clone();
                "question.dismiss"
            } else {
                input["approvalId"] = pending["pending"][0]["approvalId"].clone();
                input["decision"] = json!("deny");
                "approval.respond"
            };
            runtime.call(&owner, method, input).await.unwrap();
            until(&runtime, &owner, &mut progress, &receipt, "completed").await;
        }
    }
    for (i, chat) in chats.iter().enumerate() {
        let workspace = runtime
            .call(&chat.token, "workspace.read", json!({}))
            .await
            .unwrap();
        assert_eq!(workspace["threads"].as_array().unwrap().len(), 1);
        assert_eq!(workspace["accounts"], json!([]));
        assert!(workspace["sidebar"].is_null());
        assert_eq!(
            workspace["projects"].as_array().unwrap().len(),
            usize::from(!chat.start["projectId"].is_null())
        );
        let id = &chat.receipt["threadId"];
        let mut replay = runtime
            .changes(&chat.token, cursor.as_str().unwrap())
            .await
            .unwrap();
        let update = json!({
            "requestId":format!("last-{i}"), "threadId":id, "title":"Last", "archived":true
        });
        runtime.call(&owner, "thread.update", update).await.unwrap();
        let mut kinds = BTreeSet::new();
        loop {
            let frame = timeout(LIMIT, replay.next()).await.unwrap().unwrap();
            let event: Value = serde_json::from_str(&frame.data).unwrap();
            assert_eq!(event["type"], frame.name);
            kinds.insert(frame.name);
            match frame.name {
                "project" => assert_eq!(event["project"]["projectId"], chat.start["projectId"]),
                "thread" | "turn" | "entry" => assert_eq!(&event[frame.name]["threadId"], id),
                "question" | "approval" | "text" => assert_eq!(&event["threadId"], id),
                other => panic!("unauthorized {other}"),
            }
            if event["thread"]["title"] == "Last" {
                assert!(
                    frame.id.is_some(),
                    "hidden sidebar cannot hide group boundary"
                );
                break;
            }
        }
        for kind in ["thread", "turn", "entry", "text", "approval", "question"] {
            assert!(kinds.contains(kind));
        }
        assert_eq!(
            kinds.contains("project"),
            !chat.start["projectId"].is_null()
        );
        let after = runtime
            .call(&chat.token, "workspace.read", json!({}))
            .await
            .unwrap();
        assert_eq!(after["threads"][0]["archived"], true);
    }
    let token = project_reader["token"].as_str().unwrap();
    let mut stream = runtime
        .changes(token, cursor.as_str().unwrap())
        .await
        .unwrap();
    runtime
        .call(
            &owner,
            "project.update",
            json!({
                "requestId":"end","projectId":project,"name":"End"
            }),
        )
        .await
        .unwrap();
    let mut seen = BTreeSet::new();
    loop {
        let frame = timeout(LIMIT, stream.next()).await.unwrap().unwrap();
        let event: Value = serde_json::from_str(&frame.data).unwrap();
        if frame.name == "project" {
            assert_eq!(event["position"], 0);
            assert_eq!(&event["project"]["projectId"], project);
            if event["project"]["name"] == "End" {
                break;
            }
            continue;
        }
        let content = match frame.name {
            "thread" | "turn" | "entry" => &event[frame.name],
            "approval" | "question" | "text" => &event,
            other => panic!("unauthorized {other}"),
        };
        assert!(chats.iter().any(|chat| &chat.start["projectId"] == project
            && content["threadId"] == chat.receipt["threadId"]));
        seen.insert(content["threadId"].as_str().unwrap().to_owned());
    }
    assert_eq!(seen.len(), 2);
    control.shutdown().await;
}

#[tokio::test]
async fn rebind_ends_connected_checkout_reader_and_restart_invalidates_cursor() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let folder = root.path().join("project");
    let project = register(&runtime, &owner, &folder, true).await;
    let issue = json!({
        "requestId":"issue", "projectId":project["projectId"], "scopes":["read","fileRead"]
    });
    let grant = runtime.call(&owner, "client.issue", issue).await.unwrap();
    let token = grant["token"].as_str().unwrap();
    let workspace = runtime
        .call(token, "workspace.read", json!({}))
        .await
        .unwrap();
    let cursor = workspace["cursor"].as_str().unwrap();
    let mut stream = runtime.changes(token, cursor).await.unwrap();
    let bind = json!({
        "requestId":"rebind", "projectId":project["projectId"], "path":folder, "trusted":false
    });
    let rebind = runtime.call(&owner, "project.bind", bind);
    let (event, result) = tokio::join!(timeout(LIMIT, stream.next()), rebind);
    result.unwrap();
    assert!(event.unwrap().is_none());
    control.shutdown().await;
    drop(runtime);
    let (runtime, owner, control) = offline(root.path()).await;
    let mut stream = runtime.changes(&owner, cursor).await.unwrap();
    assert_eq!(stream.next().await.unwrap().name, "reset");
    assert!(stream.next().await.is_none());
    control.shutdown().await;
}

#[tokio::test]
async fn workspace_read_and_follow_partition_concurrent_project_registration() {
    let root = tempfile::tempdir().unwrap();
    let (runtime, owner, control) = offline(root.path()).await;
    let create = async {
        for i in 0..10 {
            let path = root.path().join(format!("project-{i}"));
            std::fs::create_dir(&path).unwrap();
            let input = json!({"requestId":format!("create-{i}"),"path":path});
            runtime
                .call(&owner, "project.register", input)
                .await
                .unwrap();
        }
    };
    let read = async {
        let mut snapshots = vec![];
        for _ in 0..10 {
            snapshots.push(
                runtime
                    .call(&owner, "workspace.read", json!({}))
                    .await
                    .unwrap(),
            );
        }
        snapshots
    };
    let ((), snapshots) = tokio::join!(create, read);
    let final_view = runtime
        .call(&owner, "workspace.read", json!({}))
        .await
        .unwrap();
    assert_eq!(final_view["projects"].as_array().unwrap().len(), 10);
    for snapshot in snapshots {
        let mut cursor = snapshot["cursor"].as_str().unwrap().to_owned();
        let mut projects = snapshot["projects"].as_array().unwrap().clone();
        let mut stream = runtime.changes(&owner, &cursor).await.unwrap();
        while cursor != final_view["cursor"] {
            let frame = timeout(LIMIT, stream.next()).await.unwrap().unwrap();
            assert_eq!(frame.name, "project");
            let data: Value = serde_json::from_str(&frame.data).unwrap();
            projects.insert(
                data["position"].as_u64().unwrap() as usize,
                data["project"].clone(),
            );
            cursor = frame.id.unwrap();
        }
        assert_eq!(json!(projects), final_view["projects"]);
    }
    control.shutdown().await;
}
