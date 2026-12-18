use super::{
    has_choice, model_option,
    permissions::{Pending, action, decision, invalidate_tool},
    resume_method,
    rpc::request_error,
    session_id,
    updates::event,
};
use crate::worker::Event;
use serde_json::{Value, json};

#[test]
fn quota_requires_an_explicit_opencode_session_failure() {
    let classify = |method: &str, code: i64, service: &str, name: Option<&str>| {
        let error = json!({
            "code": code, "message": "private provider error: provider.quota",
            "data": {"service": service, "status": 429, "retryAfterMs": 60000, "errorName": name}
        });
        request_error(method, &error).to_string()
    };
    let prompt = "session/prompt";
    let session = |name| classify(prompt, -32603, "session", name);
    for name in [
        "provider.quota",
        "provider.chatgpt-limit",
        "provider.chatgpt-workspace-limit",
        "provider.free-limit",
        "provider.budget-limit",
        "provider.model-budget-limit",
        "provider.go-limit",
    ] {
        assert_eq!(session(Some(name)), "usage_limit", "{name}");
    }
    for name in [None, Some("provider.transport"), Some("provider.go-access")] {
        assert_eq!(session(name), "acp_request_failed", "{name:?}");
    }
    for (method, code, service, expected) in [
        (prompt, -32603, "other", "acp_request_failed"),
        (prompt, -32602, "session", "acp_request_failed"),
        ("session/load", -32603, "session", "resume_unavailable"),
        ("session/resume", -32000, "session", "reauth_required"),
    ] {
        assert_eq!(
            classify(method, code, service, Some("provider.quota")),
            expected
        );
    }
}

#[test]
fn only_advertised_sessions_resume() {
    let mut caps = json!({"sessionCapabilities":{"resume":{}},"loadSession":true});
    assert_eq!(resume_method(&caps).unwrap(), "session/resume");
    caps["sessionCapabilities"]["resume"] = json!("yes");
    assert_eq!(resume_method(&caps).unwrap(), "session/load");
    caps["loadSession"] = json!(false);
    assert!(resume_method(&caps).is_err());
}

#[test]
fn resumed_sessions_cannot_switch_identity() {
    let current = json!({"sessionId": "original"});
    assert_eq!(session_id(None, &current).unwrap(), "original");
    assert_eq!(
        session_id(Some("original"), &json!({})).unwrap(),
        "original"
    );
    assert_eq!(session_id(Some("original"), &current).unwrap(), "original");
    for invalid in [json!({"sessionId": "other"}), json!({"sessionId": null})] {
        assert!(session_id(Some("original"), &invalid).is_err());
    }
    for invalid in [
        json!({}),
        json!({"sessionId": ""}),
        json!({"sessionId": "x".repeat(513)}),
    ] {
        assert!(session_id(None, &invalid).is_err());
    }
}

#[test]
fn selects_by_config_id_including_grouped_models() {
    let state = json!({"configOptions":[
        {"type":"select","category":"mode","id":"mode"},
        {"type":"select","category":"model","id":"engine","options":[
            {"group":"OpenAI","options":[{"value":"openai/small"}]},
            {"value":"openai/large"}
        ]}
    ]});
    let option = model_option(&state).unwrap();
    assert_eq!(option["id"], "engine");
    assert!(has_choice(&option["options"], "openai/small"));
    assert!(has_choice(&option["options"], "openai/large"));
    assert!(!has_choice(&option["options"], "small"));
}

#[test]
fn one_concrete_command_with_unambiguous_once_and_reject_ids() {
    let cwd = std::env::current_dir().unwrap();
    let request = json!({
        "toolCall":{"name":"shell","title":"Build","kind":"execute","toolCallId":"build-1","status":"pending",
            "locations":[{"path":cwd}], "rawInput":{"command":"make test","cwd":cwd}},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"},
            {"kind":"allow_always","optionId":"always"}
        ]
    });
    assert_eq!(
        action(&request, &cwd).unwrap()["rawInput"]["command"],
        "make test"
    );
    let mut duplicate = request.clone();
    duplicate["toolCall"]["rawInput"]["workdir"] = json!(cwd);
    assert!(action(&duplicate, &cwd).is_none());
    let mut alternate = request.clone();
    alternate["toolCall"]["rawInput"]["cmd"] = json!("another command");
    assert!(action(&alternate, &cwd).is_none());
    for (path, value) in [
        ("/toolCall/rawInput", json!({})),
        ("/toolCall/status", json!("completed")),
        ("/toolCall/locations/0/path", json!(cwd.join("../other"))),
        ("/toolCall/rawInput/command", json!(" ")),
        ("/toolCall/rawInput/cwd", json!("/")),
        ("/toolCall/name", json!("untrusted")),
        ("/toolCall/kind", json!("other")),
        ("/toolCall/toolCallId", json!("")),
        ("/options/0/optionId", json!("always")),
        ("/options/1/optionId", json!("once")),
        ("/options/2", json!({"kind":"allow_once","optionId":"once"})),
        (
            "/options",
            json!([{"kind":"allow_always","optionId":"always"}]),
        ),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{path}");
    }
    let id = json!(0);
    assert_eq!(
        decision(&id, Some(true))["result"]["outcome"]["optionId"],
        "once"
    );
    assert_eq!(
        decision(&id, Some(false))["result"]["outcome"]["optionId"],
        "reject"
    );
    assert_eq!(
        decision(&id, None)["result"]["outcome"],
        json!({"outcome":"cancelled"})
    );
}

#[test]
fn approvals_require_complete_matching_file_diffs() {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("sample.md");
    let mut request = json!({
        "toolCall":{"title":"sample.md","name":"write","kind":"edit","toolCallId":"file-1","status":"pending",
            "locations":[{"path":path}], "rawInput":{"path":"sample.md","content":"Hello"},
            "content":[{"path":path,"type":"diff","oldText":null,"newText":"Hello"}]},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"}
        ]
    });
    let approval = action(&request, &cwd).unwrap();
    assert_eq!(approval["kind"], "fileChange");
    assert_eq!(approval["changes"], request["toolCall"]["content"]);
    for (path, value) in [
        ("/toolCall/rawInput/path", json!("elsewhere")),
        ("/toolCall/rawInput/content", json!("different")),
        ("/toolCall/content/0/oldText", json!(false)),
        ("/toolCall/content/0/path", json!("/outside")),
        ("/toolCall/content", json!([])),
        ("/toolCall/title", json!("x".repeat(65536))),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{path}");
    }
    request["toolCall"]["_meta"] = json!({"opencode/child-session":{"id":"child"}});
    assert!(action(&request, &cwd).is_none());
}

#[test]
fn edit_must_reproduce_the_entire_preview_at_one_explicit_path() {
    let cwd = std::env::current_dir().unwrap();
    let path = cwd.join("sample.md");
    let request = json!({
        "toolCall":{"title":"sample.md","name":"edit","kind":"edit","toolCallId":"edit-1","status":"pending",
            "locations":[{"path":path}],
            "rawInput":{"path":"sample.md","oldString":"one","newString":"two"},
            "content":[{"path":path,"type":"diff","oldText":"one line","newText":"two line"}]},
        "options":[
            {"kind":"allow_once","optionId":"once"},
            {"kind":"reject_once","optionId":"reject"}
        ]
    });
    assert!(action(&request, &cwd).is_some());
    for (field, value) in [
        ("/toolCall/rawInput/path", json!("another.md")),
        ("/toolCall/rawInput/oldString", json!("missing")),
        ("/toolCall/rawInput/newString", json!("unreviewed")),
        ("/toolCall/content/0/newText", json!("two lines")),
        ("/toolCall/content/0/oldText", Value::Null),
        ("/toolCall/locations/0/path", json!(cwd.join("other.md"))),
    ] {
        let mut bad = request.clone();
        *bad.pointer_mut(field).unwrap() = value;
        assert!(action(&bad, &cwd).is_none(), "{field}");
    }
    let mut ambiguous = request.clone();
    ambiguous["toolCall"]["content"][0]["oldText"] = json!("one one");
    ambiguous["toolCall"]["content"][0]["newText"] = json!("two one");
    assert!(action(&ambiguous, &cwd).is_none());
    for key in ["filePath", "patchText", "replaceAll", "other"] {
        let mut bad = request.clone();
        bad["toolCall"]["rawInput"][key] = json!(true);
        assert!(action(&bad, &cwd).is_none(), "{key}");
    }
    for name in ["patch", "apply_patch"] {
        let mut bad = request.clone();
        bad["toolCall"]["name"] = json!(name);
        bad["toolCall"]["rawInput"] = json!({
            "patchText":"*** Begin Patch\n*** Delete File: other.md\n*** End Patch"
        });
        assert!(action(&bad, &cwd).is_none(), "{name}");
    }
}

#[tokio::test]
async fn changed_or_finished_tool_invalidates_a_delayed_allow() {
    for update in [
        json!({"sessionUpdate":"tool_call_update","toolCallId":"build","status":"completed"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"build","status":"failed"}),
        json!({"sessionUpdate":"tool_call_update","toolCallId":"build","rawInput":{"command":"changed"}}),
        json!({"sessionUpdate":"tool_call","toolCallId":"build","status":"pending"}),
        json!({"toolCallId":"build","rawInput":{"command":"updated permission request"}}),
    ] {
        let (allow, receive) = tokio::sync::oneshot::channel();
        let mut pending = Some(Pending {
            id: json!(0),
            tool_id: "build".into(),
            answer: Box::pin(async move { Ok(receive.await?) }),
        });
        assert!(futures_util::poll!(&mut pending.as_mut().unwrap().answer).is_pending());
        let unrelated =
            json!({"sessionUpdate":"tool_call_update","toolCallId":"other","status":"completed"});
        assert!(invalidate_tool(&mut pending, &unrelated).is_none());
        assert_eq!(
            invalidate_tool(&mut pending, &update),
            Some(decision(&json!(0), None))
        );
        assert!(pending.is_none());
        assert!(allow.send(true).is_err());
        assert!(invalidate_tool(&mut pending, &update).is_none());
    }
}

#[test]
fn separate_agent_text_from_thoughts_and_tool_output() {
    let mut chunk =
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hi"}});
    assert!(matches!(event(&chunk).unwrap(),Some(Event::Text(t)) if t == "hi"));
    chunk["sessionUpdate"] = json!("agent_thought_chunk");
    assert!(event(&chunk).unwrap().is_none());
    let tool = json!({"sessionUpdate":"tool_call_update","toolCallId":"run","status":"completed",
        "content":[{"type":"content","content":{"type":"text","text":"result"}}],
        "rawOutput":{"metadata":{"other":"unrelated"}}});
    assert!(
        matches!(event(&tool).unwrap(),Some(Event::Tool(t)) if t.ends_with("result") && !t.contains("unrelated"))
    );
}
