use super::{Chat, KEY, frames, send};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Default)]
struct Thread {
    chat: Chat,
    model: Value,
    cwd: Value,
    held: Option<String>,
}

pub(super) fn run(args: &[String]) {
    // Report the actual launch settings. The real adapter checks them before login.
    let mut config = json!({"features":{}});
    for pair in args.windows(2).filter(|a| a[0] == "-c") {
        let (name, value) = pair[1].split_once('=').unwrap();
        let value = serde_json::from_str(value).unwrap();
        if let Some(feature) = name.strip_prefix("features.") {
            config["features"][feature] = value;
        } else {
            config[name] = value;
        }
    }
    assert!(config["cli_auth_credentials_store"] == "ephemeral");
    let sandbox = json!({"type":"readOnly","networkAccess":false});
    let mut logged_in = false;
    let mut threads = HashMap::<String, Thread>::new();
    for frame in frames() {
        let reply = |result: Value| send(json!({"id":frame["id"],"result":result}));
        let p = &frame["params"];
        let thread_id = || p["threadId"].as_str().unwrap();
        match frame["method"].as_str().unwrap() {
            "initialize" => reply(json!({"userAgent":"bench"})),
            "initialized" => {}
            "config/read" => reply(json!({"config":config})),
            "account/login/start" => {
                assert!(p["type"] == "apiKey" && p["apiKey"] == KEY);
                logged_in = true;
                reply(json!({"type":"apiKey"}));
                send(json!({"method":"account/login/completed",
                    "params":{"loginId":null,"success":true,"error":null}}));
            }
            "account/read" => {
                assert!(logged_in && p["refreshToken"] == false);
                reply(json!({"account":{"type":"apiKey"},"requiresOpenaiAuth":true}));
            }
            "thread/start" | "thread/resume" => {
                assert!(logged_in && p["sandbox"] == "read-only" && p["dynamicTools"].is_null());
                let id = if frame["method"] == "thread/start" {
                    assert!(p["environments"] == json!([]));
                    super::session_id(threads.len())
                } else {
                    assert!(thread_id().starts_with("bench-") && p["excludeTurns"] == true);
                    thread_id().to_owned()
                };
                let thread = threads.entry(id.clone()).or_default();
                thread.chat.resumed = frame["method"] == "thread/resume";
                thread.model = json!(p["model"].as_str().unwrap_or("default"));
                thread.cwd = p["cwd"].clone();
                reply(
                    json!({"thread":{"id":id},"modelProvider":"openai","model":thread.model,
                    "sandbox":sandbox,"cwd":thread.cwd,"approvalPolicy":"never","approvalsReviewer":"user"}),
                );
            }
            "thread/settings/update" => {
                assert!(threads.contains_key(thread_id()) && p["sandboxPolicy"] == sandbox);
                reply(json!({}));
            }
            "thread/read" => {
                let thread = &threads[thread_id()];
                reply(
                    json!({"thread":{"id":thread_id(),"cwd":thread.cwd,"model":thread.model,
                    "modelProvider":"openai","environments":[],"ephemeral":false}}),
                );
            }
            "turn/start" => {
                let id = thread_id();
                let thread = threads.get_mut(id).unwrap();
                assert!(
                    thread.held.is_none()
                        && p["cwd"] == thread.cwd
                        && p["sandboxPolicy"] == sandbox
                );
                let answer = thread.chat.answer(&p["input"][0]["text"]);
                let turn = answer.id;
                reply(json!({"turn":{"id":turn,"status":"inProgress","items":[]}}));
                send(json!({"method":"item/agentMessage/delta","params":{
                    "threadId":id,"turnId":turn,"itemId":"m","delta":answer.text}}));
                if answer.hold {
                    thread.held = Some(turn);
                    continue;
                }
                send(json!({"method":"item/completed","params":{
                    "threadId":id,"turnId":turn,"item":{"id":"m","type":"agentMessage","text":answer.text}}}));
                finish(id, &turn, "completed");
            }
            "turn/interrupt" => {
                let turn = threads.get_mut(thread_id()).unwrap().held.take().unwrap();
                assert!(p["turnId"] == turn);
                reply(json!({}));
                finish(thread_id(), &turn, "interrupted");
            }
            _ => panic!("unexpected Codex method"),
        }
    }
}

fn finish(thread: &str, turn: &str, status: &str) {
    send(json!({"method":"turn/completed","params":{
        "threadId":thread,"turn":{"id":turn,"status":status}}}));
}
