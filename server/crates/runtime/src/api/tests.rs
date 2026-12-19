mod receipts;

use super::{
    registry::{METHODS, method_by_name},
    route::Handler,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[test]
fn every_discovered_method_has_valid_schemas_and_a_typed_example() {
    let mut names = BTreeSet::new();
    for m in METHODS.iter() {
        assert!(names.insert(&m.info.name));
        match m.run {
            Handler::Read(_) | Handler::External(_) => assert!(!m.info.mutation, "{}", m.info.name),
            Handler::Write(_) | Handler::ExternalWrite { .. } => {
                assert!(m.info.mutation, "{}", m.info.name)
            }
            Handler::Remote(_) => {}
        }
        let description = m.describe();
        let input = description.input_schema;
        assert_eq!(input["type"], "object", "{}", m.info.name);
        assert_eq!(
            description.result_schema["type"], "object",
            "{}",
            m.info.name
        );
        assert!((m.accepts)(m.example.clone()), "{}", m.info.name);
        assert_eq!(m.info.mutation, m.example.get("requestId").is_some());
        assert_eq!(
            m.info.mutation,
            input["required"]
                .as_array()
                .is_some_and(|fields| fields.iter().any(|field| field == "requestId"))
        );
    }
}

#[test]
fn registered_input_types_accept_all_sample_requests() {
    let discovery: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/discovery.json")).unwrap();
    let thread: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/thread.json")).unwrap();
    for request in discovery["requests"].as_array().unwrap() {
        let method = method_by_name(request["method"].as_str().unwrap()).unwrap();
        assert!((method.accepts)(request["params"].clone()));
    }
    for name in [
        "thread.start",
        "approval.respond",
        "turn.start",
        "turn.cancel",
    ] {
        let m = method_by_name(name).unwrap();
        assert!((m.accepts)(thread[name].clone()));
    }
}

#[test]
fn requests_reject_alternative_serde_representations() {
    for (name, field, invalid) in [
        ("approval.respond", "decision", json!({"allowOnce":null})),
        ("remote.approval.respond", "decision", json!({"deny":null})),
        ("client.issue", "scopes", json!(["read", {"approve":null}])),
        (
            "thread.start",
            "location",
            json!({"kind":"local","base":"main"}),
        ),
        (
            "thread.start",
            "location",
            json!({"kind":"newWorktree","base":"main","extra":true}),
        ),
        ("thread.start", "location", json!(["local"])),
        ("thread.start", "location", json!(["newWorktree", "main"])),
        ("thread.start", "access", json!({"edit":null})),
        ("thread.start", "effort", json!({"high":null})),
        ("remote.thread.start", "access", json!({"edit":null})),
        (
            "remote.thread.start",
            "location",
            json!({"kind":"local","extra":null}),
        ),
        ("task.create", "access", json!({"edit":null})),
        (
            "task.create",
            "trigger",
            json!({"kind":"schedule","dueAt":1,"repeat":[60,5]}),
        ),
        ("task.create", "trigger", json!(["event", "foo"])),
        ("attachment.upload", "mediaType", json!({"text/plain":null})),
        ("session.import", "source", json!({"claude":null})),
        ("session.preview", "source", json!({"codex":null})),
        ("mcp.register", "access", json!({"projectRead":null})),
        ("mcp.discover", "access", json!({"projectRead":null})),
        (
            "mcp.register",
            "tools",
            json!([["version", "tool", null, {}, null]]),
        ),
        ("question.respond", "answers", json!([["1", "yes"]])),
    ] {
        let route = method_by_name(name).unwrap();
        let mut request = route.example.clone();
        request[field] = invalid;
        assert!(
            !(route.accepts)(request),
            "{name} accepted malformed {field}"
        );
    }
}

#[test]
fn strict_request_shapes_preserve_defaults_and_opaque_tool_data() {
    for (name, fields) in [
        (
            "thread.start",
            json!({"location":{"kind":"local"},"effort":null,"attachmentIds":[]}),
        ),
        (
            "remote.thread.start",
            json!({"location":{"kind":"newWorktree","base":"main"},"effort":"high"}),
        ),
        (
            "task.create",
            json!({"trigger":{"kind":"schedule","dueAt":1,"repeat":null}}),
        ),
        (
            "mcp.call",
            json!({"arguments":{"access":{"edit":null},"tools":[["opaque"]]}}),
        ),
    ] {
        let route = method_by_name(name).unwrap();
        let mut request = route.example.clone();
        request
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        assert!((route.accepts)(request), "{name}");
    }
}
