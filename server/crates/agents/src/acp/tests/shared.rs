//! Each route gets its own Peer and local request IDs. No child is launched.
use super::connection::{ID, MODEL, config, peer, reply, sent, task, update};
use crate::{
    Provider, Task,
    acp::{Session, Worker},
};
use lil_code_protocol::{Access, ReasoningEffort};
use serde_json::{Value, json};
use zeroize::Zeroizing;

const HOME: &str = "fixture-home";

async fn initialize(capabilities: Value) -> Worker {
    let task = task();
    let init = json!({"protocolVersion":1,"agentCapabilities":capabilities});
    let (mut io, requests, events) = peer(&task, vec![reply(1, init)]);
    let worker = Worker::initialize(&mut io, &task).await.unwrap();
    drop(io);
    let frames = sent(requests);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["method"], "initialize");
    assert_eq!(frames[0]["params"]["clientCapabilities"], json!({}));
    assert!(events.into_iter().next().is_none());
    worker
}

async fn open(worker: &Worker) -> Session {
    let task = task();
    let mut state = config("engine", MODEL);
    state["sessionId"] = json!(ID);
    let (mut io, requests, events) = peer(
        &task,
        vec![
            reply(1, state),
            update("first"),
            reply(2, json!({"stopReason":"end_turn"})),
        ],
    );
    let mut chat = Session::default();
    worker.turn(&mut io, &task, &mut chat, HOME).await.unwrap();
    io.finish().unwrap();
    drop(io);
    let frames = sent(requests);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["method"], "session/new");
    assert_eq!(frames[0]["params"], json!({"cwd":task.cwd,"mcpServers":[]}));
    assert_eq!(frames[1]["method"], "session/prompt");
    assert_eq!(
        events.into_iter().collect::<Vec<_>>(),
        [r#"session ["fixture-home","fixture"]"#, "first"]
    );
    chat
}

#[tokio::test]
async fn one_handshake_serves_a_new_chat_a_restored_sibling_and_a_follow_up() {
    for (caps, method) in [
        (
            json!({"sessionCapabilities":{"resume":{}}}),
            "session/resume",
        ),
        (json!({"loadSession":true}), "session/load"),
    ] {
        let worker = initialize(caps).await;
        let mut first = open(&worker).await;
        let mut sibling = task();
        sibling.session = Some("second".into());
        let (mut io, requests, events) = peer(
            &sibling,
            vec![
                reply(1, config("engine", "openai/default")),
                reply(2, config("engine", MODEL)),
                update("wrong chat"),
                reply(3, json!({"stopReason":"end_turn"})),
            ],
        );
        worker
            .turn(&mut io, &sibling, &mut Session::default(), HOME)
            .await
            .unwrap();
        drop(io);
        let frames = sent(requests);
        assert_eq!(frames[0]["method"], method);
        assert_eq!(frames[1]["method"], "session/set_config_option");
        assert_eq!(frames[2]["method"], "session/prompt");
        assert!(frames.iter().all(|v| v["params"]["sessionId"] == "second"));
        assert_eq!(
            events.into_iter().collect::<Vec<_>>(),
            [r#"session ["fixture-home","second"]"#]
        );

        let mut follow = task();
        follow.session = Some(ID.into());
        follow.prompt = "continue".into();
        let (mut io, requests, _events) =
            peer(&follow, vec![reply(3, json!({"stopReason":"end_turn"}))]);
        worker
            .turn(&mut io, &follow, &mut first, HOME)
            .await
            .unwrap();
        drop(io);
        let frames = sent(requests);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["method"], "session/prompt");
        assert_eq!(frames[0]["params"]["sessionId"], ID);
        assert_eq!(frames[0]["params"]["prompt"][0]["text"], "continue");
    }
}

#[tokio::test]
async fn only_restricted_opencode_can_start_a_shared_connection() {
    let key = Zeroizing::new("synthetic-key".to_owned());
    for (provider, access, model) in [
        (Provider::OpenCode(key.clone().into()), Access::Read, MODEL),
        (Provider::OpenCode(key.clone().into()), Access::Edit, MODEL),
        (
            Provider::Gemini(key.clone().into()),
            Access::None,
            "gemini-2.5-flash",
        ),
        (
            Provider::Antigravity(key.into()),
            Access::None,
            "gemini-3.1-pro",
        ),
    ] {
        let input = Task {
            provider,
            access,
            model: Some(model.into()),
            ..task()
        };
        let (mut io, requests, _events) = peer(&input, vec![]);
        assert!(Worker::initialize(&mut io, &input).await.is_err());
        drop(io);
        assert!(sent(requests).is_empty());
    }
}

#[tokio::test]
async fn a_new_sibling_cannot_change_credentials_sandbox_or_input_kind() {
    let worker = initialize(json!({})).await;
    let changes: &[fn(&mut Task)] = &[
        |t| t.provider = Provider::OpenCode(Zeroizing::new("replacement".to_owned()).into()),
        |t| t.provider = Provider::Gemini(Zeroizing::new("synthetic-key".to_owned()).into()),
        |t| t.access = Access::Read,
        |t| t.access = Access::Edit,
        |t| t.cwd = "/other".into(),
        |t| t.effort = Some(ReasoningEffort::High),
        |t| t.image_urls.push("image".into()),
    ];
    for change in changes {
        let mut sibling = task();
        change(&mut sibling);
        let (mut io, requests, events) = peer(&sibling, vec![]);
        assert!(
            worker
                .turn(&mut io, &sibling, &mut Session::default(), HOME)
                .await
                .is_err()
        );
        drop(io);
        assert!(sent(requests).is_empty());
        assert!(events.into_iter().next().is_none());
    }
}

#[tokio::test]
async fn warm_chats_cannot_swap_worker_or_native_session() {
    let worker = initialize(json!({})).await;
    let another = initialize(json!({})).await;
    for (selected, id) in [(&worker, "other"), (&another, ID)] {
        let mut session = open(&worker).await;
        let mut follow = task();
        follow.session = Some(id.into());
        let (mut io, requests, events) = peer(&follow, vec![]);
        let err = selected
            .turn(&mut io, &follow, &mut session, HOME)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "resume_unavailable");
        drop(io);
        assert!(sent(requests).is_empty());
        assert!(events.into_iter().next().is_none());
    }
}

#[tokio::test]
async fn a_resume_mismatch_cannot_trigger_a_prompt_or_save_a_new_id() {
    let worker = initialize(json!({"loadSession":true})).await;
    let mut saved = task();
    saved.session = Some(ID.into());
    let (mut io, requests, events) = peer(&saved, vec![reply(1, json!({"sessionId":"other"}))]);
    let err = worker
        .turn(&mut io, &saved, &mut Session::default(), HOME)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "resume_mismatch");
    drop(io);
    assert_eq!(sent(requests).len(), 1);
    assert!(events.into_iter().next().is_none());
}
