//! Google CLI policies use the same framed transport as the OpenCode tests.
use super::connection::{ID, peer, reply, sent, task, update};
use crate::{Provider, Task, acp::Session};
use serde_json::{Value, json};
use zeroize::Zeroizing;

const GEMINI: &str = "gemini-2.5-flash";
const AGY: &str = "gemini-3.1-pro";

fn google(model: &str) -> Task {
    let key = Zeroizing::new("synthetic-google-key".to_owned()).into();
    Task {
        provider: if model == GEMINI {
            Provider::Gemini(key)
        } else {
            Provider::Antigravity(key)
        },
        model: Some(model.to_owned()),
        ..task()
    }
}

fn handshake(model: &str) -> Vec<Value> {
    if model == GEMINI {
        vec![reply(
            1,
            json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}}),
        )]
    } else {
        vec![
            reply(
                1,
                json!({"protocolVersion":1,
                    "authMethods":[{"id":"gemini-api-key","name":"API key"}],
                    "agentCapabilities":{"sessionCapabilities":{"resume":{}}}
                }),
            ),
            reply(2, json!({})),
        ]
    }
}

fn selection(model: &str, current: &str) -> Value {
    if model == GEMINI {
        json!({"models":{"currentModelId":current,
            "availableModels":[{"modelId":model,"name":"Fixture"}]}})
    } else {
        json!({"configOptions":[{"id":"model","category":"model","type":"select",
            "currentValue":current,"options":[{"value":model,"name":"Fixture"}]}]})
    }
}

#[tokio::test]
async fn restore_filters_replayed_history_and_refuses_host_access() {
    for model in [GEMINI, AGY] {
        let mut task = google(model);
        task.session = Some(ID.to_owned());
        let mut frames = handshake(model);
        let open_id = if model == GEMINI { 2 } else { 3 };
        if model == GEMINI {
            frames.push(update("saved history"));
        }
        frames.extend([
            reply(open_id, selection(model, model)),
            json!({"jsonrpc":"2.0","id":"read","method":"fs/read_text_file",
                   "params":{"sessionId":ID,"path":"/isolated/private"}}),
            json!({"jsonrpc":"2.0","id":"try","method":"session/request_permission",
                   "params":{"sessionId":ID,"toolCall":{"toolCallId":"shell","kind":"execute"},
                   "options":[{"optionId":"once","kind":"allow_once","name":"Allow"}]}}),
            update("current"),
            reply(open_id + 1, json!({"stopReason":"end_turn"})),
        ]);
        let (mut io, requests, events) = peer(&task, frames);
        Session::default().turn(&mut io, &task).await.unwrap();
        io.finish().unwrap();
        drop(io);
        assert_eq!(
            events.into_iter().collect::<Vec<_>>(),
            [format!("session {ID}"), "current".into()]
        );
        let sent = sent(requests);
        let open = if model == GEMINI {
            assert_eq!(sent[1]["method"], "session/load");
            &sent[1]
        } else {
            assert_eq!(sent[1]["method"], "authenticate");
            assert_eq!(sent[1]["params"], json!({"methodId":"gemini-api-key"}));
            assert_eq!(sent[2]["method"], "session/resume");
            &sent[2]
        };
        assert_eq!(
            open["params"],
            json!({"sessionId":ID,"cwd":task.cwd,"mcpServers":[]})
        );
        assert_eq!(sent[sent.len() - 2]["error"]["code"], -32601);
        assert_eq!(
            sent.last().unwrap()["result"]["outcome"]["outcome"],
            "cancelled"
        );
    }
}

#[tokio::test]
async fn antigravity_needs_one_unambiguous_api_key_method() {
    let task = google(AGY);
    let key = json!({"id":"gemini-api-key"});
    for methods in [json!([{"id":"personal"}]), json!([key, key])] {
        let init = reply(1, json!({"protocolVersion":1,"authMethods":methods}));
        let (mut io, requests, events) = peer(&task, vec![init]);
        let err = Session::default().turn(&mut io, &task).await.unwrap_err();
        drop(io);
        assert_eq!(err.to_string(), "reauth_required");
        assert!(events.into_iter().next().is_none());
        assert_eq!(sent(requests).len(), 1);
    }
}

#[tokio::test]
async fn an_unchanged_model_after_selection_prevents_prompt_submission() {
    for model in [GEMINI, AGY] {
        let task = google(model);
        let mut frames = handshake(model);
        let open_id = if model == GEMINI { 2 } else { 3 };
        let mut state = selection(model, "gemini-other");
        state["sessionId"] = json!(ID);
        frames.push(reply(open_id, state.clone()));
        frames.push(reply(open_id + 1, state));
        let (mut io, requests, events) = peer(&task, frames);
        let err = Session::default().turn(&mut io, &task).await.unwrap_err();
        drop(io);
        assert_eq!(err.to_string(), "model_unavailable");
        assert!(events.into_iter().next().is_none());
        let requests = sent(requests);
        let method = if model == GEMINI {
            "session/set_model"
        } else {
            "session/set_config_option"
        };
        assert_eq!(requests.last().unwrap()["method"], method);
    }
}
