use super::{Chat, frames, send, session_id};
use serde_json::{Value, json};

fn reply(id: &Value, result: Value) {
    send(json!({"jsonrpc":"2.0","id":id,"result":result}));
}

pub(super) fn run() {
    let mut chat = Chat::default();
    let mut session = Value::Null;
    let mut held = None;
    for frame in frames() {
        assert!(frame["jsonrpc"] == "2.0");
        let id = &frame["id"];
        let p = &frame["params"];
        match frame["method"].as_str().unwrap() {
            "initialize" => reply(
                id,
                json!({"protocolVersion":1,
                "agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}),
            ),
            "session/new" | "session/resume" => {
                session = if frame["method"] == "session/new" {
                    json!(session_id(0))
                } else {
                    assert!(p["sessionId"].as_str().unwrap().starts_with("bench-"));
                    chat.resumed = true;
                    p["sessionId"].clone()
                };
                reply(
                    id,
                    json!({"sessionId":session,"configOptions":[{
                        "id":"model","type":"select","category":"model","name":"Model",
                        "currentValue":"openai/test","options":[{"name":"test","value":"openai/test"}]
                    }]}),
                );
            }
            "session/prompt" => {
                assert!(held.is_none() && session.is_string() && p["sessionId"] == session);
                let answer = chat.answer(&p["prompt"][0]["text"]);
                send(json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":session,"update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":answer.text}}}}));
                if answer.hold {
                    held = Some(id.clone());
                } else {
                    reply(id, json!({"stopReason":"end_turn"}));
                }
            }
            "session/cancel" => {
                assert!(p["sessionId"] == session);
                reply(&held.take().unwrap(), json!({"stopReason":"cancelled"}));
            }
            _ => panic!("unexpected ACP method"),
        }
    }
}
