//! Exercise page authentication and atomic cursor updates through the public API.

use lil_code_protocol::error::Error;
use lil_code_store::{
    Db,
    replica::{Authority, Validators, apply, export_allowed},
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

// No application record format is admitted by this fixture.
const RULES: Validators = Validators {
    settings: |_, _, _| Err(Error::invalid("Unsupported fixture setting")),
    attachment: |_, _, _| Err(Error::forbidden()),
    item: |_| Err(Error::forbidden()),
    interaction: |_| Err(Error::forbidden()),
    safe_patch: |_, _| Ok(false),
};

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
    author.remember("binding", "p", &"device-only").unwrap();
    author.put("pin", "p", &true).unwrap();
    author.put("unknown", "p", &"unreviewed").unwrap();
    let batch = export_allowed(&author, 0, &roster, &RULES).unwrap();
    assert!(batch.continues_from(0));
    assert!(!batch.more);
    assert_eq!(batch.through, author.revision().unwrap());
    let install = || {
        assert_eq!(apply(&reader, batch.clone(), &roster, &RULES).unwrap(), 1);
        reader.remember("cursor", &id, &batch.through).unwrap();
    };
    let tx = reader.transaction().unwrap();
    install();
    tx.rollback().unwrap();
    assert_eq!(reader.revision().unwrap(), 0);
    assert_eq!(reader.local::<i64>("cursor", &id).unwrap(), None);

    let tx = reader.transaction().unwrap();
    install();
    tx.commit().unwrap();
    drop(reader);
    let reader = Db::open(&path, "temporary reader").unwrap();
    assert_eq!(
        reader.local::<i64>("cursor", &id).unwrap(),
        Some(batch.through)
    );
    assert!(reader.get::<bool>("pin", "p").unwrap());
    assert!(reader.local::<String>("binding", "p").unwrap().is_none());
    assert_eq!(
        reader.get::<String>("unknown", "p").unwrap_err().code,
        "not_found"
    );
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
    author.put("pin", "p", &true).unwrap();
    author
        .put(
            "preference",
            "theme",
            &json!({"key":"theme","value":"dark"}),
        )
        .unwrap();
    author.put("pin", "q", &true).unwrap();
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
    assert!(reader.list::<bool>("pin").unwrap().is_empty());
}
