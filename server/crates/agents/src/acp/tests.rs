mod connection;
mod extra;
mod shared;

use super::{
    models::{has_choice, model_option},
    resume_method,
    rpc::{Pending, decision, invalidate_tool, request_error},
    session_id,
    updates::event,
};
use crate::{Event, opencode::OpenCode};
use serde_json::json;

#[test]
fn quota_requires_an_explicit_opencode_session_failure() {
    let classify = |method: &str, code: i64, service: &str, name: Option<&str>| {
        let error = json!({
            "code": code, "message": "private provider error: provider.quota",
            "data": {"service": service, "status": 429, "retryAfterMs": 60000, "errorName": name}
        });
        request_error(&OpenCode, method, &error).to_string()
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
    let option = model_option(&state).unwrap().unwrap();
    assert_eq!(option["id"], "engine");
    assert!(has_choice(&option["options"], "openai/small"));
    assert!(has_choice(&option["options"], "openai/large"));
    assert!(!has_choice(&option["options"], "small"));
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
            allow_once: "once",
            reject_once: "reject",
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

#[test]
fn gemini_model_ids_are_plain_bounded_identifiers() {
    use super::gemini_model;
    assert!(gemini_model("gemini-2.5-flash"));
    assert!(gemini_model("gemini-3.1-pro"));
    assert!(gemini_model(&format!("gemini-{}", "x".repeat(121))));
    for invalid in [
        "gemini",
        "gemini-",
        "gemini--",
        "gemini-other/provider",
        "gemini-secret\n",
        "gemini-🚀",
        "gemini-xyz.",
        "openai/other",
        &format!("gemini-{}", "x".repeat(122)),
    ] {
        assert!(!gemini_model(invalid));
    }
}

#[test]
fn invalid_or_ambiguous_model_settings_cannot_fall_back() {
    for bad in [
        json!({"configOptions":"model"}),
        json!({"configOptions":[{"id":"model","type":"boolean"}]}),
        json!({"configOptions":[{"id":"engine","type":"select","category":"model"},
             {"id":"model","type":"select"}]}),
    ] {
        assert!(model_option(&bad).is_err());
    }
}
