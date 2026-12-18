use super::{Authority, Batch, MAX_BODY, apply, export_allowed, freeze, prune, wire::Record};
use crate::{db::Db, error::Result};
use lil_code_protocol::{Item, Patch};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use tempfile::TempDir;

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
    let tx = to.conn.unchecked_transaction()?;
    let bytes = serde_json::to_vec(&batch)?;
    assert!(bytes.len() < 8 * 1024 * 1024);
    let count = apply(to, serde_json::from_slice(&bytes)?, allowed)?;
    tx.commit()?;
    Ok(count)
}

fn change(db: &Db, key: &str, value: &str) {
    db.put("preference", key, &json!({"key":key,"value":value}))
        .unwrap()
}

fn preference(db: &Db, key: &str) -> String {
    db.get::<Value>("preference", key).unwrap()["value"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn an_intermediate_replica_can_restart_and_forward_without_the_original_device() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "sender");
    let b = open(&dir, "intermediate");
    let c = open(&dir, "receiver");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b, &c]);
    let account = crate::uid();
    let credential = format!("credential:{account}");
    a.remember(
        "binding",
        "p",
        &json!({"path":"/sample/local","trusted":true}),
    )
    .unwrap();
    a.put("project", "p", &json!({"projectId":"p","name":"Example"}))
        .unwrap();
    let initial = export_allowed(&a, 0, &allowed).unwrap();
    let cursor = initial.through;
    assert_eq!(incoming(&b, initial, &allowed).unwrap(), 1);

    // A new account and a key created after the first sync must follow it.
    a.put(
        "account",
        &account,
        &json!({"accountId":account,"agent":"fake","name":"Sandbox"}),
    )
    .unwrap();
    a.put(
        "account",
        &credential,
        &json!({"agent":"fake","credential":"dummy-replica-value"}),
    )
    .unwrap();
    let next = export_allowed(&a, cursor, &allowed).unwrap();
    assert_eq!(incoming(&b, next.clone(), &allowed).unwrap(), 2);
    let revision = b.revision().unwrap();
    assert_eq!(incoming(&b, next, &allowed).unwrap(), 0);
    assert_eq!(b.revision().unwrap(), revision);
    let original_sigs = export_allowed(&a, 0, &allowed)
        .unwrap()
        .records
        .iter()
        .map(|r| r.sig.clone())
        .collect::<Vec<_>>();
    let relay = b.id();
    drop(a);
    drop(b);

    let b = open(&dir, "intermediate");
    assert_eq!(b.id(), relay);
    let forwarded = export_allowed(&b, 0, &allowed).unwrap();
    assert_eq!(incoming(&c, forwarded, &allowed).unwrap(), 3);
    assert_eq!(
        export_allowed(&c, 0, &allowed)
            .unwrap()
            .records
            .iter()
            .map(|r| r.sig.clone())
            .collect::<Vec<_>>(),
        original_sigs
    );
    assert_eq!(
        c.get::<Value>("account", &credential).unwrap()["credential"],
        "dummy-replica-value"
    );
    assert!(c.local::<Value>("binding", "p").unwrap().is_none());
    assert_eq!(
        incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
        0
    );
    assert_eq!(b.revision().unwrap(), revision);

    c.put("account", &credential, &Value::Null).unwrap();
    c.put("account", &account, &Value::Null).unwrap();
    let stale = export_allowed(&b, 0, &allowed).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
        2
    );
    assert_eq!(incoming(&b, stale, &allowed).unwrap(), 0);
    assert!(b.get::<Value>("account", &credential).is_err());
    assert!(b.get::<Value>("account", &account).is_err());
}

#[test]
fn offline_edits_converge_and_later_edits_win() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "a");
    let b = open(&dir, "b");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    change(&a, "theme", "dark");
    change(&b, "theme", "light");
    change(&a, "shortcut.send", "Command-Return");
    change(&b, "defaultAgent", "fake");
    let first = export_allowed(&a, 0, &allowed).unwrap();
    let second = export_allowed(&b, 0, &allowed).unwrap();
    incoming(&b, first, &allowed).unwrap();
    incoming(&a, second, &allowed).unwrap();
    let winner = if a.id() > b.id() { "dark" } else { "light" };
    assert_eq!(preference(&b, "theme"), winner);
    assert_eq!(preference(&a, "theme"), winner);
    assert_eq!(preference(&b, "shortcut.send"), "Command-Return");
    assert_eq!(preference(&a, "defaultAgent"), "fake");
    change(&a, "theme", "system");
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
        1
    );
    assert_eq!(preference(&b, "theme"), "system");
}

#[test]
fn tampering_and_unauthorized_changes_cannot_advance_local_state() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "source");
    let b = open(&dir, "target");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    change(&a, "theme", "dark");
    change(&a, "defaultModel", "fixture");
    let mut page = export_allowed(&a, 0, &allowed).unwrap();
    assert!(incoming(&b, page.clone(), &active(&b.id(), &[&b])).is_err());
    page.records[1].stamp += 1;
    assert!(incoming(&b, page, &allowed).is_err());
    assert_eq!(b.revision().unwrap(), 0);
    a.put(
        "preference",
        "theme",
        &json!({"key":"defaultAgent","value":"fake"}),
    )
    .unwrap();
    assert!(incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).is_err());
    assert_eq!(b.revision().unwrap(), 0);
}

#[test]
fn thread_ids_and_child_records_belong_to_their_original_owner() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "owner");
    let b = open(&dir, "other");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let thread = |owner: String| json!({"threadId":"t","ownerId":owner,"projectId":"p","title":"Test","turnId":"u","agent":"fake","location":{"kind":"local"},"access":"read","status":"completed","updatedAt":1});
    a.put("thread", "t", &thread(a.id())).unwrap();
    a.put(
        "turn",
        "u",
        &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"number":1,"status":"completed"}),
    )
    .unwrap();
    a.put("item", "m", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"itemId":"m","position":1,"role":"tool","text":"result"})).unwrap();
    a.put("patch", "u", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"files":[],"preexisting":[],"available":true})).unwrap();
    a.put("pin", "t", &true).unwrap();
    a.put("organization", "t", &false).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
        6
    );
    assert_eq!(b.get::<Item>("item", "m").unwrap().text, "result");
    b.put("thread", "t", &thread(a.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    b.put("thread", "t", &thread(b.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    let after = b.revision().unwrap();
    b.put(
        "turn",
        "u2",
        &json!({"threadId":"t","turnId":"u2","ownerId":b.id(),"number":2,"status":"completed"}),
    )
    .unwrap();
    assert!(incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).is_err());
    assert!(a.get::<Value>("turn", "u2").is_err());
    let mut local = thread(b.id());
    local["path"] = json!("/private/fixture");
    b.put("thread", "t", &local).unwrap();
    assert!(export_allowed(&b, 0, &allowed).is_err());
}

#[test]
fn removal_only_preserves_explicitly_accepted_versions() {
    let dir = tempfile::tempdir().unwrap();
    let founder = open(&dir, "founder");
    let old = open(&dir, "old");
    let other = open(&dir, "offline");
    let founder_id = founder.id();
    let before = active(&founder_id, &[&founder, &old, &other]);
    change(&old, "theme", "dark");
    change(&old, "defaultAgent", "fake");
    let accepted = export_allowed(&old, 0, &before).unwrap();
    incoming(&founder, accepted.clone(), &before).unwrap();
    let removed = BTreeSet::from([old.id()]);
    let allowed = Authority {
        removed: &removed,
        ..active(&founder_id, &[&founder, &other])
    };
    let tx = founder.conn.unchecked_transaction().unwrap();
    freeze(&founder, &old.id()).unwrap();
    assert_eq!(prune(&founder, &old.id()).unwrap(), 0);
    tx.commit().unwrap();
    change(&old, "theme", "light");
    let later = export_allowed(&old, 0, &before).unwrap();
    assert!(incoming(&founder, later.clone(), &allowed).is_err());
    assert!(
        export_allowed(&old, 0, &allowed)
            .unwrap()
            .records
            .is_empty()
    );

    incoming(&other, later, &before).unwrap();
    assert_eq!(prune(&other, &old.id()).unwrap(), 2);
    let before_tampering = other.revision().unwrap();
    let page = export_allowed(&founder, 0, &allowed).unwrap();
    let mut forged = page.clone();
    forged.records[1].proof = forged.records[0].proof.clone();
    assert!(incoming(&other, forged, &allowed).is_err());
    assert!(incoming(&other, accepted, &allowed).is_err());
    assert_eq!(other.revision().unwrap(), before_tampering);
    assert_eq!(incoming(&other, page, &allowed).unwrap(), 2);
    assert_eq!(preference(&other, "theme"), "dark");
    drop(other);
    let other = open(&dir, "offline");
    assert_eq!(prune(&other, &old.id()).unwrap(), 0);
    let relayed = export_allowed(&other, 0, &allowed).unwrap();
    assert_eq!(relayed.records.len(), 2);
    assert_eq!(incoming(&founder, relayed, &allowed).unwrap(), 0);
}

#[test]
fn profile_removal_beats_offline_rename_and_key_rotation_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let original = open(&dir, "original");
    let offline = open(&dir, "offline");
    let founder = original.id();
    let allowed = active(&founder, &[&original, &offline]);
    let id = crate::uid();
    let key = format!("credential:{id}");
    let profile = |name: &str| json!({"accountId":id,"name":name,"agent":"fake"});
    let secret = |credential: &str| json!({"credential":credential,"agent":"fake"});
    original.put("account", &id, &profile("Fixture")).unwrap();
    original
        .put("account", &key, &secret("dummy-initial"))
        .unwrap();
    let initial = export_allowed(&original, 0, &allowed).unwrap();
    incoming(&offline, initial.clone(), &allowed).unwrap();

    original.put("account", &id, &Value::Null).unwrap();
    original.put("account", &key, &Value::Null).unwrap();
    let removed = export_allowed(&original, 0, &allowed).unwrap();
    assert_eq!(removed.records.len(), 1);
    assert_eq!(removed.records[0].id, id);

    // Simulate a disconnected machine with much later logical timestamps.
    offline.observe(100).unwrap();
    offline
        .put("account", &key, &secret("dummy-rotated"))
        .unwrap();
    offline.put("account", &id, &profile("Renamed")).unwrap();
    let renamed = export_allowed(&offline, 0, &allowed).unwrap();
    let highest = renamed.records.iter().map(|r| r.stamp).max().unwrap();
    for (name, first, last) in [
        ("removed-first", &removed, &renamed),
        ("removed-last", &renamed, &removed),
    ] {
        let replica = open(&dir, name);
        let allowed = active(&founder, &[&original, &offline, &replica]);
        incoming(&replica, initial.clone(), &allowed).unwrap();
        incoming(&replica, first.clone(), &allowed).unwrap();
        incoming(&replica, last.clone(), &allowed).unwrap();
        assert_eq!(incoming(&replica, renamed.clone(), &allowed).unwrap(), 0);
        assert!(replica.get::<Value>("account", &id).is_err());
        assert!(replica.get::<Value>("account", &key).is_err());
        let records = export_allowed(&replica, 0, &allowed).unwrap().records;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, id);
        assert_eq!(records[0].body, "null");
        change(&replica, "theme", "dark");
        let after = export_allowed(&replica, 0, &allowed).unwrap();
        assert!(
            after
                .records
                .iter()
                .any(|r| r.kind == "preference" && r.stamp > highest)
        );
    }

    // Even in a mixed page, the key cannot survive the profile tombstone.
    let mut mixed = removed.clone();
    mixed.records.insert(0, renamed.records[0].clone());
    incoming(&offline, mixed, &allowed).unwrap();
    assert_eq!(
        export_allowed(&offline, 0, &allowed).unwrap().records.len(),
        1
    );
    // A stale key on disk must never be relayed beside a removed profile.
    offline
        .put("account", &key, &secret("dummy-orphan"))
        .unwrap();
    assert_eq!(
        export_allowed(&offline, 0, &allowed).unwrap().records.len(),
        1
    );
}

#[test]
fn legacy_private_patches_cannot_be_sent_or_forwarded_and_do_not_stall_sync() {
    let temp = tempfile::tempdir().unwrap();
    let a = open(&temp, "origin");
    let b = open(&temp, "replica");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let export_old = |id: &str, path: &str| {
        let patch = json!({"ownerId":founder,"threadId":"thread","turnId":id,
            "files":[{"path":path,"status":"modified","patch":"fake-private-value","truncated":false}],
            "preexisting":[],"available":true});
        a.put("patch", id, &patch).unwrap();
    };
    export_old("old", ".env");
    let legacy: Record = a
        .conn
        .query_row(
            "SELECT kind,id,stamp,writer,body,sig FROM records WHERE kind='patch' AND id='old'",
            [],
            |row| {
                Ok(Record {
                    kind: row.get(0)?,
                    id: row.get(1)?,
                    stamp: row.get(2)?,
                    writer: row.get(3)?,
                    body: row.get(4)?,
                    sig: row.get(5)?,
                    proof: None,
                })
            },
        )
        .unwrap();
    let root = temp.path().join("checkout");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("single"), "test").unwrap();
    std::fs::hard_link(root.join("single"), temp.path().join("alias")).unwrap();
    a.remember("checkout", "thread", &root).unwrap();
    a.remember(
        "checkoutIdentity",
        "thread",
        &crate::projects::checkout::identity(&root).unwrap(),
    )
    .unwrap();
    export_old("alias", "single");
    change(&a, "theme", "dark");
    let mut page = export_allowed(&a, 0, &allowed).unwrap();
    assert_eq!(page.through, a.revision().unwrap());
    assert_eq!(page.records.len(), 1);
    assert_eq!(page.records[0].kind, "preference");
    // Simulate an older client that still exports a signed sensitive patch.
    page.records.insert(0, legacy);
    assert_eq!(incoming(&b, page, &allowed).unwrap(), 1);
    assert!(b.get::<Patch>("patch", "old").is_err());
    assert_eq!(preference(&b, "theme"), "dark");
    assert_eq!(export_allowed(&b, 0, &allowed).unwrap().records.len(), 1);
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
    let page = export_allowed(&db, 0, &allowed).unwrap();
    assert!(page.more);
    assert_eq!(page.records.len(), 1);
    assert!(serde_json::to_vec(&page).unwrap().len() < 8 * 1024 * 1024);
    db.put("patch", "a", &patch("a", "updated")).unwrap();
    let tail = export_allowed(&db, page.through, &allowed).unwrap();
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
    let page = export_allowed(&author, 0, &before).unwrap();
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
    let retained = export_allowed(&founder, 0, &after).unwrap();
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
    let mut page = export_allowed(&author, 0, &allowed).unwrap();
    page.records.push(page.records[0].clone());
    assert!(incoming(&receiver, page.clone(), &allowed).is_err());
    assert_eq!(receiver.revision().unwrap(), 0);
    page.records.truncate(1);
    assert_eq!(incoming(&receiver, page.clone(), &allowed).unwrap(), 1);

    let record = &mut page.records[0];
    record.body = "false".into();
    let signed =
        crate::db::signing_bytes(&record.kind, &record.id, record.stamp, &id, &record.body)
            .unwrap();
    record.sig = B64.encode(author.transport_key().sign(&signed).to_bytes());
    assert_eq!(
        incoming(&receiver, page, &allowed).unwrap_err().code,
        "record_fork"
    );
    assert!(receiver.get::<bool>("pin", "thread").unwrap());
    assert_eq!(receiver.revision().unwrap(), 1);
}
