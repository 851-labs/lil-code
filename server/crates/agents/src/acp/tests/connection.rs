//! A pair of local pipes exercises the real JSON framing and turn boundary.
//! Each batch is bounded and fits in the pipe, with no child or network.
use super::super::Session;
use crate::{Event, Peer, Provider, Runtime, Task};
use anyhow::Result;
use miso_protocol::{Access, EntryContent};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, PipeReader, Write, pipe},
    os::fd::OwnedFd,
    sync::mpsc,
};
use tokio::process::{ChildStdin, ChildStdout};
use zeroize::Zeroizing;

pub(super) const ID: &str = "fixture";
pub(super) const MODEL: &str = "openai/selected";

pub(super) fn task() -> Task {
    Task {
        provider: Provider::OpenCode(Zeroizing::new("synthetic-key".to_owned()).into()),
        cwd: "/isolated".into(),
        prompt: "first".into(),
        image_urls: vec![],
        session: None,
        model: Some(MODEL.into()),
        access: Access::None,
        effort: None,
    }
}

struct Observer(mpsc::Sender<String>);

impl Runtime for Observer {
    fn emit(&mut self, event: Event) -> Result<()> {
        let message = match event {
            Event::Session(id) => format!("session {id}"),
            Event::Text(text) => text,
            Event::Entry(_, EntryContent::Tool { state, output, .. }) => {
                format!("{} {output:?}", json!(state))
            }
            _ => panic!("unexpected event"),
        };
        self.0.send(message)?;
        Ok(())
    }
}

pub(super) fn peer(task: &Task, frames: Vec<Value>) -> (Peer, PipeReader, mpsc::Receiver<String>) {
    let (requests, tx) = pipe().unwrap();
    let (rx, mut replies) = pipe().unwrap();
    for frame in frames {
        writeln!(replies, "{frame}").unwrap();
    }
    let (events, receiver) = mpsc::channel();
    let io = Peer {
        provider: task.provider.clone(),
        access: task.access,
        filter: Default::default(),
        metadata: Default::default(),
        pipes: crate::peer::Pipes::Direct {
            input: ChildStdin::from_std(OwnedFd::from(tx).into()).unwrap(),
            reader: tokio::io::BufReader::new(
                ChildStdout::from_std(OwnedFd::from(rx).into()).unwrap(),
            ),
            buffer: vec![],
        },
        output: Box::new(Observer(events)),
        visible: false,
        plan_id: crate::uid(),
    };
    (io, requests, receiver)
}

pub(super) fn sent(requests: PipeReader) -> Vec<Value> {
    BufReader::new(requests)
        .lines()
        .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
        .collect()
}

pub(super) fn reply(id: u32, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

pub(super) fn config(id: &str, current: &str) -> Value {
    json!({"configOptions":[{"type":"select","category":"model","id":id,
        "currentValue":current,"options":[{"value":MODEL}]}]})
}

pub(super) fn update(text: &str) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":ID,"update":{"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":text}}
    }})
}

fn start() -> Vec<Value> {
    let mut opened = config("engine", "openai/default");
    opened["sessionId"] = json!(ID);
    vec![
        reply(1, json!({"protocolVersion":1})),
        update("history"),
        reply(2, opened),
        reply(3, config("engine", MODEL)),
        update("one"),
        reply(4, json!({"stopReason":"end_turn"})),
    ]
}

#[tokio::test]
async fn one_handshake_distinct_prompt_ids_and_sinks() {
    let mut frames = start();
    frames.extend([update("two"), reply(5, json!({"stopReason":"end_turn"}))]);
    let mut task = task();
    let (mut io, requests, first) = peer(&task, frames);
    let mut session = Session::default();
    session.turn(&mut io, &task).await.unwrap();
    io.finish().unwrap();

    task.session = Some(ID.into());
    task.prompt = "second".into();
    let (events, second) = mpsc::channel();
    let mut io = io.detach().attach(Box::new(Observer(events)), &task);
    session.turn(&mut io, &task).await.unwrap();
    io.finish().unwrap();
    drop(io);
    assert_eq!(
        first.into_iter().collect::<Vec<_>>(),
        ["session fixture", "one"]
    );
    assert_eq!(
        second.into_iter().collect::<Vec<_>>(),
        ["session fixture", "two"]
    );

    let sent = sent(requests);
    let methods = sent
        .iter()
        .map(|v| v["method"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/prompt",
            "session/prompt"
        ]
    );
    assert_eq!(sent[2]["params"]["configId"], "engine");
    assert_eq!(sent[3]["id"], 4);
    assert_eq!(sent[4]["id"], 5);
    assert_eq!(sent[4]["params"]["prompt"][0]["text"], "second");
}

#[tokio::test]
async fn mismatched_context_cannot_submit_or_reinitialize_a_warm_session() {
    let changes: &[fn(&mut Task)] = &[
        |t| t.session = None,
        |t| t.session = Some("elsewhere".into()),
        |t| t.model = Some("openai/other".into()),
        |t| t.access = Access::Edit,
        |t| t.cwd = "/other".into(),
        |t| t.provider = Provider::OpenCode(Zeroizing::new("replacement".to_owned()).into()),
    ];
    for change in changes {
        let mut task = task();
        let (mut io, requests, _first) = peer(&task, start());
        let mut session = Session::default();
        session.turn(&mut io, &task).await.unwrap();
        task.session = Some(ID.into());
        change(&mut task);
        let (events, next) = mpsc::channel();
        let mut io = io.detach().attach(Box::new(Observer(events)), &task);
        assert_eq!(
            session.turn(&mut io, &task).await.unwrap_err().to_string(),
            "resume_unavailable"
        );
        drop(io);
        assert!(next.into_iter().next().is_none());
        assert_eq!(sent(requests).len(), 4);
    }
}

#[tokio::test]
async fn model_confirmation_must_match_both_id_and_value_before_prompt() {
    for wrong in [config("other", MODEL), config("engine", "another/provider")] {
        let task = task();
        let mut frames = start();
        frames[3] = reply(3, wrong);
        let (mut io, requests, events) = peer(&task, frames);
        let err = Session::default().turn(&mut io, &task).await.unwrap_err();
        drop(io);
        assert_eq!(err.to_string(), "model_unavailable");
        assert!(events.into_iter().next().is_none());
        assert_eq!(sent(requests).len(), 3);
    }
}

#[tokio::test]
async fn duplicate_response_and_model_drift_poison_the_connection() {
    let mut switched = config("engine", "openai/changed");
    switched["sessionUpdate"] = json!("config_option_update");
    for stale in [
        reply(4, json!({"stopReason":"end_turn"})),
        json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":ID,"update":switched}}),
    ] {
        let mut task = task();
        let mut frames = start();
        frames.push(stale);
        let (mut io, requests, _events) = peer(&task, frames);
        let mut session = Session::default();
        session.turn(&mut io, &task).await.unwrap();
        task.session = Some(ID.into());
        let err = session.turn(&mut io, &task).await.unwrap_err();
        assert!(matches!(
            err.to_string().as_str(),
            "unexpected_acp_response" | "model_unavailable"
        ));
        assert!(session.turn(&mut io, &task).await.is_err());
        drop(io);
        assert_eq!(sent(requests).len(), 5);
    }
}

#[tokio::test]
async fn dropping_a_turn_leaves_no_route_for_another_prompt() {
    use futures_util::FutureExt;
    let mut task = task();
    let (mut io, _requests, _events) = peer(&task, start());
    let mut session = Session::default();
    session.turn(&mut io, &task).await.unwrap();
    task.session = Some(ID.into());
    // Keep the other end open, with no reply to the new prompt.
    let (rx, _hold) = pipe().unwrap();
    let crate::peer::Pipes::Direct { reader, .. } = &mut io.pipes else {
        unreachable!()
    };
    *reader = tokio::io::BufReader::new(ChildStdout::from_std(OwnedFd::from(rx).into()).unwrap());
    assert!(session.turn(&mut io, &task).now_or_never().is_none());
    assert_eq!(
        session
            .turn(&mut io, &task)
            .now_or_never()
            .unwrap()
            .unwrap_err()
            .to_string(),
        "resume_unavailable"
    );
}

#[tokio::test]
async fn google_agents_require_an_explicit_model_and_no_project_access() {
    let key = Zeroizing::new("synthetic-key".to_owned());
    for provider in [
        Provider::Gemini(key.clone().into()),
        Provider::Antigravity(key.into()),
    ] {
        for (access, model) in [
            (Access::Read, Some("gemini-2.5-flash")),
            (Access::Edit, Some("gemini-3.1-pro")),
            (Access::None, None),
            (Access::None, Some("openai/other")),
        ] {
            let mut task = task();
            task.provider = provider.clone();
            task.model = model.map(str::to_owned);
            task.access = access;
            let (mut io, requests, _events) = peer(&task, vec![]);
            assert!(Session::default().turn(&mut io, &task).await.is_err());
            drop(io);
            assert!(sent(requests).is_empty());
        }
    }
}

#[tokio::test]
async fn legacy_model_changes_only_select_an_advertised_gemini_model() {
    let mut task = task();
    task.provider = Provider::Gemini(Zeroizing::new("synthetic-key".to_owned()).into());
    task.model = Some("gemini-2.5-flash".into());
    for available in [true, false] {
        let choices = if available {
            json!([{"modelId":task.model}])
        } else {
            json!([])
        };
        let (mut io, requests, _events) = peer(
            &task,
            vec![
                reply(1, json!({"protocolVersion":1})),
                reply(
                    2,
                    json!({"sessionId":ID,"models":{
                        "currentModelId":"gemini-default","availableModels":choices
                    }}),
                ),
                reply(3, json!({})),
                reply(4, json!({"stopReason":"end_turn"})),
            ],
        );
        let result = Session::default().turn(&mut io, &task).await;
        drop(io);
        let sent = sent(requests);
        if available {
            result.unwrap();
            assert_eq!(sent[2]["method"], "session/set_model");
            assert_eq!(
                sent[2]["params"],
                json!({"sessionId":ID,"modelId":task.model})
            );
            assert_eq!(sent[3]["method"], "session/prompt");
        } else {
            assert_eq!(result.unwrap_err().to_string(), "model_unavailable");
            assert_eq!(sent.len(), 2);
        }
    }
}

#[tokio::test]
async fn show_tool_text_without_the_key_or_private_details() {
    let (mut io, _requests, events) = peer(&task(), vec![]);
    let mut tools = crate::tools::Tools::default();
    let text = |text: &str| json!([{"type":"content","content":{"type":"text","text":text}}]);
    for (content, status) in [
        (text("draft"), "in_progress"),
        (text("uses synthetic-key here"), "completed"),
        // The end of a key can arrive in the next result.
        (text("synthetic-"), "completed"),
        (text("key"), "completed"),
        (
            json!([{"type":"diff","path":"/private","newText":"x"}]),
            "failed",
        ),
        // Text that was replaced or never shown still counts.
        (text("synthetic-"), "in_progress"),
        (text("key"), "completed"),
    ] {
        for update in [
            json!({"sessionUpdate":"tool_call","toolCallId":"private","title":"secret","kind":"execute"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"private","status":status,"content":content}),
        ] {
            super::super::updates::apply(&mut io, &mut tools, &update)
                .await
                .unwrap();
        }
    }
    let shown: Vec<_> = events
        .try_iter()
        .filter(|e| !e.starts_with("\"running"))
        .collect();
    assert_eq!(
        shown,
        [
            // Reusing an ID interrupts the call before it.
            "\"interrupted\" None",
            r#""completed" Some("uses [redacted] here")"#,
            r#""completed" Some("synthetic-")"#,
            r#""completed" Some("[redacted]")"#,
            r#""failed" None"#,
            "\"interrupted\" None",
            r#""completed" Some("[redacted]")"#,
        ]
    );
}
