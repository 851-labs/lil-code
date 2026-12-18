//! Validate the offline catalog and sample responses without starting a profile.
use lil_code_protocol::{Failure, Patch, Projects, Receipt, Refresh, Snapshot};
use lil_code_runtime::api_reference;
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
    check::<Refresh>(&json!({}));
    check::<Refresh>(&json!({"projectId":"p1"}));
}
