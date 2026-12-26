//! The small v1 conversation contract over a real loopback connection.

use super::{Client, Error, LIMIT, Server};
use miso::client::{ChangeBatch, Changes};
use miso_protocol::{
    Cancel, Decision, Describe, Empty, Respond, Snapshot, StartTurn, Status, ThreadQuery,
    ThreadsQuery,
    methods::{
        API_DESCRIBE, APPROVAL_RESPOND, PROJECT_LIST, THREAD_LIST, THREAD_READ, THREAD_START,
        TURN_CANCEL, TURN_START, WORKSPACE_READ,
    },
};
use serde_json::json;
use tokio::time::timeout;

async fn wait_for(client: &Client, events: &mut Changes, id: &str, status: Status) -> Snapshot {
    let query = ThreadQuery {
        thread_id: id.into(),
        before: None,
        limit: None,
    };
    timeout(LIMIT, async {
        loop {
            let snapshot = client.request(THREAD_READ, &query).await.unwrap();
            if snapshot.thread.status == status {
                return snapshot;
            }
            assert!(matches!(
                events.next().await.unwrap(),
                Some(ChangeBatch::Saved { .. })
            ));
        }
    })
    .await
    .expect("no progress on the expected turn")
}

#[tokio::test]
async fn from_discovery_through_approval_follow_up_and_stop() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let mut server = Server::spawn(
        Server::command(&root.path().join("profile")),
        "v1 test profile",
        LIMIT,
    )
    .await;
    let client = Client::new(&server.base, server.owner.clone()).unwrap();
    let session = client.discover().await.unwrap();
    assert!(session.has_capability("approvals") && session.has_capability("sse"));
    assert!(session.supports(THREAD_START) && session.supports(APPROVAL_RESPOND));
    assert!(session.grant.unwrap().allows("approve"));
    let description = client
        .request(
            API_DESCRIBE,
            &Describe {
                method: THREAD_START.name().into(),
            },
        )
        .await
        .unwrap();
    assert!(description.input_schema["properties"]["effort"].is_object());

    client
        .call(
            "project.register",
            &json!({"requestId":"register","path":project,"trusted":true}),
        )
        .await
        .unwrap();
    let projects = client.request(PROJECT_LIST, &Empty {}).await.unwrap();
    let project_id = &projects.projects[0].project_id;
    let view = client.request(WORKSPACE_READ, &Empty {}).await.unwrap();
    let mut events = client.events_after(&view.cursor).await.unwrap();

    // Preserve the original JSON. A typed round trip can omit explicit nulls.
    let mut start = json!({"requestId":"start","projectId":project_id,"agent":"fake","prompt":"ask","access":"edit","effort":null});
    let receipt = client.call(THREAD_START.name(), &start).await.unwrap();
    assert_eq!(
        client.call(THREAD_START.name(), &start).await.unwrap(),
        receipt
    );
    start.as_object_mut().unwrap().remove("effort");
    assert!(matches!(client.call(THREAD_START.name(), &start).await,
        Err(Error::Rejected {status:409,code,..}) if code == "request_conflict"));
    let threads = client
        .request(
            THREAD_LIST,
            &ThreadsQuery {
                project_id: Some(project_id.clone()),
                include_archived: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(threads.threads.len(), 1);
    let id = &threads.threads[0].thread_id;
    assert_eq!(id, receipt["threadId"].as_str().unwrap());

    let waiting = wait_for(&client, &mut events, id, Status::Waiting).await;
    let approval = &waiting.pending[0];
    assert_eq!(approval.scope, "once");
    assert_eq!(approval.action["kind"], "demo");
    let decision = Respond {
        request_id: "deny".into(),
        thread_id: id.clone(),
        turn_id: approval.turn_id.clone(),
        approval_id: approval.approval_id.clone(),
        decision: Decision::Deny,
    };
    let mut invalid = json!(decision);
    invalid["decision"] = json!({"allowOnce":null});
    assert!(
        matches!(client.call(APPROVAL_RESPOND.name(), &invalid).await,
        Err(Error::Rejected {status:400,code,..}) if code == "invalid_params")
    );
    for _ in 0..2 {
        assert!(
            client
                .request(APPROVAL_RESPOND, &decision)
                .await
                .unwrap()
                .ok
        );
    }
    let done = wait_for(&client, &mut events, id, Status::Completed).await;
    assert!(done.pending.is_empty());
    assert_eq!(
        done.entries
            .iter()
            .filter(|item| matches!(&item.kind,miso_protocol::EntryContent::Tool{output:Some(text),..} if text=="denied"))
            .count(),
        1
    );
    let next = client
        .request(
            TURN_START,
            &StartTurn {
                access: None,
                expected_head_turn_id: Some(done.thread.turn_id.clone()),
                request_id: "follow".into(),
                thread_id: id.clone(),
                prompt: "wait".into(),
                attachment_ids: vec![],
            },
        )
        .await
        .unwrap();
    let stop = Cancel {
        request_id: "stop".into(),
        thread_id: id.clone(),
        turn_id: next.turn_id,
    };
    assert!(client.request(TURN_CANCEL, &stop).await.unwrap().ok);
    let stopped = wait_for(&client, &mut events, id, Status::Cancelled).await;
    assert_eq!(stopped.turns.len(), 2);
    assert_eq!(stopped.thread.turn_id, stop.turn_id);
    server.child.kill().await.unwrap();
}
