//! Exercise page authentication and atomic cursor updates through the public API.

#[path = "replication/sidebar.rs"]
mod sidebar;

use miso_protocol::error::Error;
use miso_store::kinds;
use miso_store::{
    Db,
    replica::{Authority, Validators, apply, export_allowed, freeze},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const THREAD: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::THREAD);
const PREFERENCE: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::PREFERENCE);
const UNKNOWN: kinds::Shared<String> = kinds::Shared::new("unknown");

// No application record format is admitted by this fixture.
const RULES: Validators = Validators {
    settings: |_, _, _, _, _| Err(Error::invalid("Unsupported fixture setting")),
    attachment: |_, _, _| Err(Error::forbidden()),
    item: |_| Err(Error::forbidden()),
    interaction: |_| Err(Error::forbidden()),
    safe_patch: |_, _| Ok(false),
};

#[test]
fn replicated_threads_preserve_project_and_account_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let author = Db::open(&dir.path().join("author"), "temporary author").unwrap();
    let reader = Db::open(&dir.path().join("reader"), "temporary reader").unwrap();
    let id = author.id();
    let roster = Authority {
        founder: &id,
        active: BTreeSet::from([id.clone(), reader.id()]),
        removed: &BTreeSet::new(),
    };
    let send = |thread: &Value| {
        let cursor = author.revision().unwrap();
        author
            .write(THREAD, thread["threadId"].as_str().unwrap(), thread)
            .unwrap();
        let page = export_allowed(&author, cursor, &roster, &RULES)?;
        let tx = reader.transaction().unwrap();
        let result = apply(&reader, page, &roster, &RULES);
        tx.commit().unwrap();
        result
    };
    let mut chat = json!({
        "threadId":"t","projectId":null,"ownerId":id,"title":"conversation",
        "agent":"codex","accountId":"account","location":{"kind":"local"},
        "access":"none","turnId":"u","status":"completed","updatedAt":1
    });
    for (field, value) in [
        ("access", json!("read")),
        ("access", json!("edit")),
        ("location", json!({"kind":"newWorktree","base":"main"})),
        ("baseCommit", json!("abc")),
        ("projectId", json!("")),
        ("accountId", json!("")),
        ("agent", json!("")),
    ] {
        let mut bad = chat.clone();
        bad[field] = value;
        assert_eq!(send(&bad).unwrap_err().code, "invalid_params");
    }
    let mut local_view = chat.clone();
    local_view["path"] = json!("/private/checkout");
    assert_eq!(send(&local_view).unwrap_err().code, "forbidden");
    assert_eq!(reader.revision().unwrap(), 0);
    assert_eq!(send(&chat).unwrap(), 1);
    chat["turnId"] = json!("next");
    assert_eq!(send(&chat).unwrap(), 1);
    for (field, value) in [
        ("projectId", json!("different-scope")),
        ("accountId", json!("another-account")),
        ("agent", json!("claude")),
    ] {
        let mut bad = chat.clone();
        bad[field] = value;
        assert_eq!(send(&bad).unwrap_err().code, "forbidden");
    }
    assert_eq!(reader.read(THREAD, "t").unwrap(), chat);

    // Changing the permission of a project thread must not detach its history.
    chat["threadId"] = json!("bound");
    chat["projectId"] = json!("p");
    chat["access"] = json!("read");
    assert_eq!(send(&chat).unwrap(), 1);
    chat["turnId"] = json!("downgraded");
    chat["access"] = json!("none");
    assert_eq!(send(&chat).unwrap(), 1);
    chat["projectId"] = Value::Null;
    assert_eq!(send(&chat).unwrap_err().code, "forbidden");
    let stored = reader.read(THREAD, "bound").unwrap();
    assert_eq!(stored["projectId"], "p");
    assert_eq!(stored["access"], "none");
}

#[test]
fn a_peer_page_and_its_cursor_survive_restart_only_after_commit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reader");
    let author = Db::open(&dir.path().join("author"), "temporary author").unwrap();
    let reader = Db::open(&path, "temporary reader").unwrap();
    let id = author.id();
    let roster = Authority {
        founder: &id,
        active: BTreeSet::from([id.clone(), reader.id()]),
        removed: &BTreeSet::new(),
    };
    author
        .write_local(
            kinds::BINDING,
            "p",
            &miso_protocol::Binding {
                path: "device-only".into(),
                trusted: false,
            },
        )
        .unwrap();
    author.write(kinds::PIN, "p", &true).unwrap();
    author
        .write(UNKNOWN, "p", &"unreviewed".to_owned())
        .unwrap();
    let batch = export_allowed(&author, 0, &roster, &RULES).unwrap();
    assert!(batch.continues_from(0));
    assert!(!batch.more);
    assert_eq!(batch.through, author.revision().unwrap());
    let install = || {
        assert_eq!(apply(&reader, batch.clone(), &roster, &RULES).unwrap(), 1);
        reader
            .write_local(kinds::CURSOR, &id, &batch.through)
            .unwrap();
    };
    let tx = reader.transaction().unwrap();
    install();
    tx.rollback().unwrap();
    assert_eq!(reader.revision().unwrap(), 0);
    assert_eq!(reader.read_local(kinds::CURSOR, &id).unwrap(), None);

    let tx = reader.transaction().unwrap();
    install();
    tx.commit().unwrap();
    drop(reader);
    let reader = Db::open(&path, "temporary reader").unwrap();
    assert_eq!(
        reader.read_local(kinds::CURSOR, &id).unwrap(),
        Some(batch.through)
    );
    assert!(reader.read(kinds::PIN, "p").unwrap());
    assert!(reader.read_local(kinds::BINDING, "p").unwrap().is_none());
    assert_eq!(reader.read(UNKNOWN, "p").unwrap_err().code, "not_found");
    let tx = reader.transaction().unwrap();
    assert_eq!(apply(&reader, batch, &roster, &RULES).unwrap(), 0);
    tx.commit().unwrap();
    assert_eq!(reader.revision().unwrap(), 1);
}

#[test]
fn all_signatures_are_verified_before_validation_and_installation() {
    let dir = tempfile::tempdir().unwrap();
    let author = Db::open(&dir.path().join("author"), "temporary author").unwrap();
    let reader = Db::open(&dir.path().join("reader"), "temporary reader").unwrap();
    let id = author.id();
    let roster = Authority {
        founder: &id,
        active: BTreeSet::from([id.clone(), reader.id()]),
        removed: &BTreeSet::new(),
    };
    author.write(kinds::PIN, "p", &true).unwrap();
    author
        .write(PREFERENCE, "theme", &json!({"key":"theme","value":"dark"}))
        .unwrap();
    author.write(kinds::PIN, "q", &true).unwrap();
    let good = export_allowed(&author, 0, &roster, &RULES).unwrap();
    let mut wire = serde_json::to_value(&good).unwrap();
    wire["records"][2]["sig"] = Value::String("invalid".into());
    let bad = serde_json::from_value(wire).unwrap();
    let tx = reader.transaction().unwrap();
    assert_eq!(
        apply(&reader, bad, &roster, &RULES).unwrap_err().code,
        "forbidden"
    );
    assert_eq!(
        apply(&reader, good, &roster, &RULES).unwrap_err().message,
        "Unsupported fixture setting"
    );
    // The first pin must not be installed even when the caller commits.
    tx.commit().unwrap();
    assert_eq!(reader.revision().unwrap(), 0);
    assert!(reader.list(kinds::PIN).unwrap().is_empty());
}

#[test]
fn v1_pin_bytes_and_retention_proof_survive_forwarding() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};

    let dir = tempfile::tempdir().unwrap();
    let author = Db::open(&dir.path().join("author"), "temporary author").unwrap();
    let founder = Db::open(&dir.path().join("founder"), "temporary founder").unwrap();
    let id = author.id();
    let founder_id = founder.id();
    let before = Authority {
        founder: &founder_id,
        active: BTreeSet::from([founder_id.clone(), id.clone()]),
        removed: &BTreeSet::new(),
    };
    author.write(kinds::PIN, "thread", &true).unwrap();
    let page = export_allowed(&author, 0, &before, &RULES).unwrap();
    // Pin each protocol byte independently of the serializer and signing helper.
    let body = format!(r#"["lil-code/record/1","pin","thread",1,"{id}","true"]"#);
    let sig = B64.encode(author.transport_key().sign(body.as_bytes()).to_bytes());
    let frame = format!(
        r#"{{"through":1,"more":false,"records":[{{"kind":"pin","id":"thread","stamp":1,"writer":"{id}","body":"dHJ1ZQ","sig":"{sig}"}}]}}"#
    );
    assert_eq!(serde_json::to_string(&page).unwrap(), frame);
    assert!(frame.len() < 8 * 1024 * 1024);
    let received = serde_json::from_str(&frame).unwrap();
    let tx = founder.transaction().unwrap();
    assert_eq!(apply(&founder, received, &before, &RULES).unwrap(), 1);
    tx.commit().unwrap();

    let tx = founder.transaction().unwrap();
    freeze(&founder, &id).unwrap();
    tx.commit().unwrap();
    let after = Authority {
        founder: &founder_id,
        active: BTreeSet::from([founder_id.clone()]),
        removed: &BTreeSet::from([id.clone()]),
    };
    let retained = export_allowed(&founder, 0, &after, &RULES).unwrap();
    let message = format!(r#"["lil-code/retained-record/1","{id}","{sig}"]"#);
    let proof = B64.encode(founder.transport_key().sign(message.as_bytes()).to_bytes());
    let mut expected: Value = serde_json::from_str(&frame).unwrap();
    expected["records"][0]["proof"] = json!(proof);
    assert_eq!(serde_json::to_value(retained).unwrap(), expected);
}
