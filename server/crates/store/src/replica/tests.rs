//! Pin signed wire bytes, page boundaries and rejection of record forks.
//! Real domain checks run at the server boundary. These fixtures admit
//! only pins and patches for a single synthetic filename.

use super::{Authority, Batch, MAX_BODY, Validators, apply, export_allowed, freeze};
use crate::{Db, Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tempfile::TempDir;

const RULES: Validators = Validators {
    settings: |_, _, _| Err(Error::forbidden()),
    attachment: |_, _, _| Err(Error::forbidden()),
    item: |_| Err(Error::forbidden()),
    interaction: |_| Err(Error::forbidden()),
    safe_patch: |_, patch| {
        Ok(patch.preexisting.is_empty()
            && patch.files.iter().all(|file| file.path == "fixture.txt"))
    },
};

fn export(db: &Db, after: i64, authority: &Authority<'_>) -> Result<Batch> {
    export_allowed(db, after, authority, &RULES)
}

fn open(dir: &TempDir, name: &str) -> Db {
    Db::open(&dir.path().join(name), "isolated replica tests").unwrap()
}

fn active<'a>(founder: &'a str, devices: &[&Db]) -> Authority<'a> {
    static NONE: BTreeSet<String> = BTreeSet::new();
    Authority {
        founder,
        active: devices.iter().map(|d| d.id()).collect(),
        removed: &NONE,
    }
}

fn incoming(to: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
    let tx = to.transaction()?;
    let bytes = serde_json::to_vec(&batch)?;
    assert!(bytes.len() < 8 * 1024 * 1024);
    let count = apply(to, serde_json::from_slice(&bytes)?, allowed, &RULES)?;
    tx.commit()?;
    Ok(count)
}

#[test]
fn large_records_page_without_losing_changes_between_pages() {
    let dir = tempfile::tempdir().unwrap();
    let db = open(&dir, "paging");
    let founder = db.id();
    let allowed = active(&founder, &[&db]);
    let text = "\\".repeat((MAX_BODY - 512) / 2);
    let patch = |id: &str, text: &str| json!({"ownerId":db.id(),"turnId":id,"threadId":"t","files":[{"path":"fixture.txt","status":"modified","patch":text,"truncated":false}],"preexisting":[],"available":true});
    for id in ["a", "b"] {
        db.put("patch", id, &patch(id, &text)).unwrap();
    }
    let page = export(&db, 0, &allowed).unwrap();
    assert!(page.more);
    assert_eq!(page.records.len(), 1);
    assert!(serde_json::to_vec(&page).unwrap().len() < 8 * 1024 * 1024);
    db.put("patch", "a", &patch("a", "updated")).unwrap();
    let tail = export(&db, page.through, &allowed).unwrap();
    assert!(!tail.more);
    assert_eq!(tail.records.len(), 2);
    assert_eq!(tail.records[0].id, "b");
    assert_eq!(tail.records[1].id, "a");
    assert_eq!(tail.through, db.revision().unwrap());
}

#[test]
fn v1_pin_bytes_and_retention_proof_survive_forwarding() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};

    let dir = tempfile::tempdir().unwrap();
    let author = open(&dir, "author");
    let founder = open(&dir, "founder");
    let id = author.id();
    let founder_id = founder.id();
    let before = active(&founder_id, &[&founder, &author]);
    author.put("pin", "thread", &true).unwrap();
    let page = export(&author, 0, &before).unwrap();
    // Pin each protocol byte independently of the serializer and signing helper.
    let body = format!(r#"["lil-code/record/1","pin","thread",1,"{id}","true"]"#);
    let sig = B64.encode(author.transport_key().sign(body.as_bytes()).to_bytes());
    let frame = format!(
        r#"{{"through":1,"more":false,"records":[{{"kind":"pin","id":"thread","stamp":1,"writer":"{id}","body":"dHJ1ZQ","sig":"{sig}"}}]}}"#
    );
    assert_eq!(serde_json::to_string(&page).unwrap(), frame);
    assert_eq!(incoming(&founder, page, &before).unwrap(), 1);
    freeze(&founder, &id).unwrap();
    let removed = BTreeSet::from([id.clone()]);
    let after = Authority {
        removed: &removed,
        ..active(&founder_id, &[&founder])
    };
    let retained = export(&founder, 0, &after).unwrap();
    let message = format!(r#"["lil-code/retained-record/1","{id}","{sig}"]"#);
    let proof = B64.encode(founder.transport_key().sign(message.as_bytes()).to_bytes());
    let mut expected: Value = serde_json::from_str(&frame).unwrap();
    expected["records"][0]["proof"] = json!(proof);
    assert_eq!(serde_json::to_value(retained).unwrap(), expected);
}

#[test]
fn duplicate_page_keys_and_same_writer_forks_leave_the_original_unchanged() {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};

    let dir = tempfile::tempdir().unwrap();
    let author = open(&dir, "author");
    let receiver = open(&dir, "receiver");
    let id = author.id();
    let allowed = active(&id, &[&author, &receiver]);
    author.put("pin", "thread", &true).unwrap();
    let mut page = export(&author, 0, &allowed).unwrap();
    let mut duplicate = page.clone();
    duplicate.records.push(page.records[0].clone());
    duplicate.through = 2;
    assert_eq!(
        incoming(&receiver, duplicate, &allowed)
            .unwrap_err()
            .message,
        "Duplicate key in replication page"
    );
    assert_eq!(receiver.revision().unwrap(), 0);
    assert_eq!(incoming(&receiver, page.clone(), &allowed).unwrap(), 1);

    let record = &mut page.records[0];
    record.body = "false".into();
    let signed =
        crate::records::signing_bytes(&record.kind, &record.id, record.stamp, &id, &record.body)
            .unwrap();
    record.sig = B64.encode(author.transport_key().sign(&signed).to_bytes());
    assert_eq!(
        incoming(&receiver, page, &allowed).unwrap_err().code,
        "record_fork"
    );
    assert!(receiver.get::<bool>("pin", "thread").unwrap());
    assert_eq!(receiver.revision().unwrap(), 1);
}
