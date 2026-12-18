use super::registry::{Handler, METHODS, method_by_name};
use lil_code_protocol::{Failure, Patch, Projects, Receipt, Refresh, Snapshot};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[test]
fn every_discovered_method_has_valid_schemas_and_a_typed_example() {
    let mut names = BTreeSet::new();
    for m in METHODS.iter() {
        assert!(names.insert(&m.info.name));
        match m.run {
            Handler::External(_) => assert!(!m.info.mutation, "{}", m.info.name),
            Handler::ExternalWrite(_) => assert!(m.info.mutation, "{}", m.info.name),
            Handler::Local(_) | Handler::Remote(_) => {}
        }
        let (input, result) = (m.schemas)();
        assert_eq!(input["type"], "object", "{}", m.info.name);
        assert_eq!(result["type"], "object", "{}", m.info.name);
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
fn public_samples_match_serde_and_the_runtime_registry() {
    let discovery: Value =
        serde_json::from_str(include_str!("../../../../fixtures/discovery.json")).unwrap();
    let thread: Value =
        serde_json::from_str(include_str!("../../../../fixtures/thread.json")).unwrap();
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
        assert_eq!(thread[name], m.example);
    }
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

#[tokio::test]
async fn a_failed_receipt_neither_publishes_nor_consumes_the_request_id() {
    use crate::{Change, Providers, open};
    use tokio::sync::broadcast::error::TryRecvError;

    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("checkout");
    std::fs::create_dir(&project).unwrap();
    let (_router, _, control) = open(
        &root.path().join("profile"),
        "isolated dispatch profile",
        Providers::default(),
        None,
        false,
    )
    .await
    .unwrap();
    let app = control.0.upgrade().unwrap();
    let mut events = app.bus.subscribe();
    let register = || {
        app.execute(
            app.owner,
            "project.register",
            json!({
                "requestId": "same",
                "path": project
            }),
        )
    };

    // Simulate failure after creating the project and before COMMIT.
    app.lock()
        .unwrap()
        .conn
        .execute_batch(
            "CREATE TEMP TRIGGER fail_receipt BEFORE INSERT ON receipts
         BEGIN SELECT RAISE(ABORT, 'simulated receipt failure'); END;",
        )
        .unwrap();
    assert_eq!(register().unwrap_err().code, "internal");
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    {
        let db = app.lock().unwrap();
        assert!(db.list::<Value>("project").unwrap().is_empty());
        assert!(!db.has_receipt("owner", "same").unwrap());
        db.conn.execute_batch("DROP TRIGGER fail_receipt").unwrap();
    }
    let result = register().unwrap();
    assert!(matches!(events.try_recv(), Ok(Change::Project(id)) if result["projectId"] == id));
    assert_eq!(register().unwrap(), result);
    assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    control.shutdown().await;
}
