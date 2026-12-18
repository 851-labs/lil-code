mod receipts;

use super::{
    registry::{METHODS, method_by_name},
    route::Handler,
};
use serde_json::Value;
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
