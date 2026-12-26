//! Validate the offline catalog and sample responses without starting a profile.
use miso_protocol::{ChangeEvent, Failure, Patch, Projects, Receipt, Reset, Snapshot};
use miso_runtime::api_reference;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[test]
fn offline_descriptions_follow_the_catalog_and_match_the_published_examples() {
    let reference = api_reference();
    assert_eq!(reference.version, 1);
    assert_eq!(reference.methods.len(), reference.descriptions.len());
    for (method, description) in reference.methods.iter().zip(&reference.descriptions) {
        assert_eq!(json!(method), json!(description.method));
    }
    let sample: Value = serde_json::from_str(include_str!("fixtures/thread.json")).unwrap();
    for name in [
        "thread.start",
        "approval.respond",
        "turn.start",
        "turn.cancel",
    ] {
        let description = reference
            .descriptions
            .iter()
            .find(|d| d.method.name == name)
            .unwrap();
        assert_eq!(description.example, sample[name]);
    }
}

#[test]
fn public_response_fixtures_round_trip_without_losing_fields() {
    let discovery: Value = serde_json::from_str(include_str!("fixtures/discovery.json")).unwrap();
    let thread: Value = serde_json::from_str(include_str!("fixtures/thread.json")).unwrap();
    fn check<T: DeserializeOwned + Serialize>(value: &Value) {
        let typed: T = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(&serde_json::to_value(typed).unwrap(), value);
    }
    check::<Failure>(&discovery["unauthorized"]);
    check::<Projects>(&discovery["project.list"]);
    check::<Receipt>(&thread["receipt"]);
    check::<Snapshot>(&thread["thread.read"]);
    check::<Patch>(&thread["changes.diff"]);
    check::<Reset>(&json!({"type":"reset"}));
    check::<ChangeEvent>(&json!({"cursor":"c","type":"removed","kind":"project","id":"p1"}));
}

/// This is the small v1 baseline. A server can add optional fields and new
/// methods. It cannot silently change a grant or require a new input here.
#[test]
fn v1_conversation_methods_retain_access_inputs_and_result_fields() {
    use std::collections::BTreeSet;

    let contract = api_reference();
    let baseline = [
        (
            "server.hello",
            "discover",
            "",
            "version deviceId capabilities maxRequestBytes",
        ),
        ("api.list", "discover", "", "methods"),
        (
            "api.describe",
            "discover",
            "method",
            "method inputSchema resultSchema example",
        ),
        ("project.list", "read", "", "projects"),
        (
            "workspace.read",
            "read",
            "",
            "cursor projects accounts agents threads",
        ),
        ("thread.list", "read", "", "threads"),
        (
            "thread.read",
            "read",
            "threadId",
            "cursor seq thread turns entries pending",
        ),
        ("thread.start", "run", "requestId prompt", "threadId turnId"),
        (
            "turn.start",
            "run",
            "requestId threadId prompt",
            "threadId turnId",
        ),
        ("turn.cancel", "run", "requestId threadId turnId", "ok"),
        (
            "approval.respond",
            "approve",
            "requestId threadId turnId approvalId decision",
            "ok",
        ),
    ];
    fn required(schema: &Value) -> BTreeSet<&str> {
        schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|key| key.as_str().unwrap())
            .collect()
    }
    for (name, grant, inputs, results) in baseline {
        let row = contract
            .descriptions
            .iter()
            .find(|d| d.method.name == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(row.method.grant, grant, "{name}");
        let fields = required(&row.input_schema);
        assert_eq!(fields, inputs.split_whitespace().collect(), "{name}");
        assert_eq!(row.method.mutation, fields.contains("requestId"), "{name}");
        assert_eq!(row.input_schema["additionalProperties"], false, "{name}");
        let available = required(&row.result_schema);
        for key in results.split_whitespace() {
            assert!(available.contains(key), "{name} must return {key}");
        }
    }
}
