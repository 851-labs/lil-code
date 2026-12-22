use super::{Chat, frames, send, session_id};
use serde_json::{Value, json};
use std::{collections::HashMap, time::SystemTime};

#[derive(Default)]
struct Session {
    chat: Chat,
    held: Option<Value>,
}

fn reply(id: &Value, result: Value) {
    send(json!({"jsonrpc":"2.0","id":id,"result":result}));
}

pub(super) fn run() {
    // A replacement worker can have the same HOME and namespace PID. New
    // sessions must not reuse the IDs of chats that have yet to resume.
    let generation = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut sessions = HashMap::<String, Session>::new();
    for frame in frames() {
        assert!(frame["jsonrpc"] == "2.0");
        let id = &frame["id"];
        let p = &frame["params"];
        let target = || p["sessionId"].as_str().unwrap();
        match frame["method"].as_str().unwrap() {
            "initialize" => reply(
                id,
                json!({"protocolVersion":1,
                "agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}),
            ),
            "session/new" | "session/resume" => {
                let resumed = frame["method"] == "session/resume";
                let session = if resumed {
                    assert!(target().starts_with("bench-"));
                    target().to_owned()
                } else {
                    format!("{}-{generation:x}", session_id(sessions.len()))
                };
                // Resume the returned ID without any on-disk transcript. Keep
                // the nonce checks intact if this session is already attached.
                let state = sessions.entry(session.clone()).or_default();
                assert!(state.held.is_none());
                state.chat.resumed = resumed;
                reply(
                    id,
                    json!({"sessionId":session,"configOptions":[{
                        "id":"model","type":"select","category":"model","name":"Model",
                        "currentValue":"openai/test","options":[{"name":"test","value":"openai/test"}]
                    }]}),
                );
            }
            "session/prompt" => {
                let state = sessions.get_mut(target()).unwrap();
                assert!(state.held.is_none());
                let answer = state.chat.answer(&p["prompt"][0]["text"]);
                send(json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":target(),"update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":answer.text}}}}));
                if answer.hold {
                    state.held = Some(id.clone());
                } else {
                    reply(id, json!({"stopReason":"end_turn"}));
                }
            }
            "session/cancel" => {
                let state = sessions.get_mut(target()).unwrap();
                reply(
                    &state.held.take().unwrap(),
                    json!({"stopReason":"cancelled"}),
                );
            }
            _ => panic!("unexpected ACP method"),
        }
    }
}
