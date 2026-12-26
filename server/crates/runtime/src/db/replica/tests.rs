//! Exercise the actual application validators on signed pages. Test edits
//! use the peer wire format, without access to the store's private records.

mod validation;

use super::{Authority, Batch, apply, export_allowed, freeze, prune};
use crate::db::fixtures;
use crate::{db::Db, error::Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use miso_store::kinds;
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
    let tx = to.transaction()?;
    let bytes = serde_json::to_vec(&batch)?;
    assert!(bytes.len() < 8 * 1024 * 1024);
    let count = apply(to, serde_json::from_slice(&bytes)?, allowed)?;
    tx.commit()?;
    Ok(count)
}

fn rows(page: &Batch) -> Vec<Value> {
    let mut wire = serde_json::to_value(page).unwrap();
    serde_json::from_value(wire["records"].take()).unwrap()
}

fn edit(page: &Batch, change: impl FnOnce(&mut Vec<Value>)) -> Batch {
    let mut wire = serde_json::to_value(page).unwrap();
    change(wire["records"].as_array_mut().unwrap());
    serde_json::from_value(wire).unwrap()
}

fn signatures(page: &Batch) -> Vec<Value> {
    rows(page).iter().map(|row| row["sig"].clone()).collect()
}

fn change(db: &Db, key: &str, value: &str) {
    db.write(fixtures::PREFERENCE, key, &json!({"key":key,"value":value}))
        .unwrap()
}

fn preference(db: &Db, key: &str) -> String {
    db.read(fixtures::PREFERENCE, key).unwrap()["value"]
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
    a.write_local(
        kinds::BINDING,
        "p",
        &miso_protocol::Binding {
            path: "/sample/local".into(),
            trusted: true,
        },
    )
    .unwrap();
    a.write(
        fixtures::PROJECT,
        "p",
        &json!({"projectId":"p","name":"Example"}),
    )
    .unwrap();
    let initial = export_allowed(&a, 0, &allowed).unwrap();
    let cursor = initial.through;
    assert_eq!(incoming(&b, initial, &allowed).unwrap(), 1);

    // A new account and a key created after the first sync must follow it.
    a.write(
        fixtures::ACCOUNT,
        &account,
        &json!({"accountId":account,"agent":"fake","name":"Sandbox","auth":"none"}),
    )
    .unwrap();
    a.write(
        fixtures::ACCOUNT,
        &credential,
        &json!({"agent":"fake","credential":"dummy-replica-value"}),
    )
    .unwrap();
    let next = export_allowed(&a, cursor, &allowed).unwrap();
    assert_eq!(incoming(&b, next.clone(), &allowed).unwrap(), 2);
    let revision = b.revision().unwrap();
    assert_eq!(incoming(&b, next, &allowed).unwrap(), 0);
    assert_eq!(b.revision().unwrap(), revision);
    let original_sigs = signatures(&export_allowed(&a, 0, &allowed).unwrap());
    let relay = b.id();
    drop(a);
    drop(b);

    let b = open(&dir, "intermediate");
    assert_eq!(b.id(), relay);
    let forwarded = export_allowed(&b, 0, &allowed).unwrap();
    assert_eq!(incoming(&c, forwarded, &allowed).unwrap(), 3);
    assert_eq!(
        signatures(&export_allowed(&c, 0, &allowed).unwrap()),
        original_sigs
    );
    assert_eq!(
        c.read(fixtures::ACCOUNT, &credential).unwrap()["credential"],
        "dummy-replica-value"
    );
    assert!(c.read_local(kinds::BINDING, "p").unwrap().is_none());
    assert_eq!(
        incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
        0
    );
    assert_eq!(b.revision().unwrap(), revision);

    c.tombstone(fixtures::ACCOUNT, &credential).unwrap();
    c.tombstone(fixtures::ACCOUNT, &account).unwrap();
    let stale = export_allowed(&b, 0, &allowed).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&c, 0, &allowed).unwrap(), &allowed).unwrap(),
        2
    );
    assert_eq!(incoming(&b, stale, &allowed).unwrap(), 0);
    assert!(b.read(fixtures::ACCOUNT, &credential).is_err());
    assert!(b.read(fixtures::ACCOUNT, &account).is_err());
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
    let page = export_allowed(&a, 0, &allowed).unwrap();
    assert!(incoming(&b, page.clone(), &active(&b.id(), &[&b])).is_err());
    let page = edit(&page, |rows| {
        rows[1]["stamp"] = json!(rows[1]["stamp"].as_i64().unwrap() + 1);
    });
    assert!(incoming(&b, page, &allowed).is_err());
    assert_eq!(b.revision().unwrap(), 0);
    a.write(
        fixtures::PREFERENCE,
        "theme",
        &json!({"key":"defaultAgent","value":"fake"}),
    )
    .unwrap();
    assert!(incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).is_err());
    assert_eq!(b.revision().unwrap(), 0);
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
    let tx = founder.transaction().unwrap();
    freeze(&founder, &old.id()).unwrap();
    assert_eq!(prune(&founder, &old.id()).unwrap(), 0);
    tx.commit().unwrap();
    change(&old, "theme", "light");
    let later = export_allowed(&old, 0, &before).unwrap();
    assert!(incoming(&founder, later.clone(), &allowed).is_err());
    assert!(rows(&export_allowed(&old, 0, &allowed).unwrap()).is_empty());

    incoming(&other, later, &before).unwrap();
    assert_eq!(prune(&other, &old.id()).unwrap(), 2);
    let before_tampering = other.revision().unwrap();
    let page = export_allowed(&founder, 0, &allowed).unwrap();
    let forged = edit(&page, |rows| rows[1]["proof"] = rows[0]["proof"].clone());
    assert!(incoming(&other, forged, &allowed).is_err());
    assert!(incoming(&other, accepted, &allowed).is_err());
    assert_eq!(other.revision().unwrap(), before_tampering);
    assert_eq!(incoming(&other, page, &allowed).unwrap(), 2);
    assert_eq!(preference(&other, "theme"), "dark");
    drop(other);
    let other = open(&dir, "offline");
    assert_eq!(prune(&other, &old.id()).unwrap(), 0);
    let relayed = export_allowed(&other, 0, &allowed).unwrap();
    assert_eq!(rows(&relayed).len(), 2);
    assert_eq!(incoming(&founder, relayed, &allowed).unwrap(), 0);
}

#[test]
fn signed_updates_cannot_change_a_known_accounts_agent_or_auth() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "sender");
    let b = open(&dir, "receiver");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let id = crate::uid();
    let profile = |agent: &str, auth: &str| json!({"accountId":id,"name":"Personal","agent":agent,"auth":auth});
    let original = profile("codex", "subscription");
    a.write(fixtures::ACCOUNT, &id, &original).unwrap();
    incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap();
    let before = b.revision().unwrap();
    change(&a, "theme", "dark");
    for update in [
        profile("claude", "subscription"),
        profile("codex", "apiKey"),
    ] {
        a.write(fixtures::ACCOUNT, &id, &update).unwrap();
        let page = export_allowed(&a, 0, &allowed).unwrap();
        assert!(matches!(incoming(&b, page, &allowed), Err(e) if e.code == "account_mismatch"));
        assert_eq!(b.revision().unwrap(), before);
        assert_eq!(b.read(fixtures::ACCOUNT, &id).unwrap(), original);
    }
}

#[test]
fn subscription_and_key_conflict_fails_in_both_orders_across_and_within_pages() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "sender");
    let b = open(&dir, "profile-first");
    let c = open(&dir, "key-first");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b, &c]);
    let id = crate::uid();
    let key = format!("credential:{id}");
    let profile =
        |auth: &str| json!({"accountId":id,"name":"Personal","agent":"codex","auth":auth});
    a.write(fixtures::ACCOUNT, &id, &profile("subscription"))
        .unwrap();
    a.write(
        fixtures::ACCOUNT,
        &key,
        &json!({"agent":"codex","credential":"synthetic"}),
    )
    .unwrap();
    let page = export_allowed(&a, 0, &allowed).unwrap();
    let before = b.revision().unwrap();
    for batch in [page.clone(), edit(&page, |r| r.reverse())] {
        assert!(matches!(incoming(&b, batch, &allowed), Err(e) if e.code == "account_mismatch"));
        assert_eq!(b.revision().unwrap(), before);
    }

    let profile_page = edit(&page, |r| r.retain(|v| v["id"] == id));
    let key_page = edit(&page, |r| r.retain(|v| v["id"] == key));
    for (target, first, second) in [
        (&b, profile_page.clone(), key_page.clone()),
        (&c, key_page, profile_page),
    ] {
        assert_eq!(incoming(target, first, &allowed).unwrap(), 1);
        let before = target.revision().unwrap();
        assert!(
            matches!(incoming(target, second, &allowed), Err(e) if e.code == "account_mismatch")
        );
        assert_eq!(target.revision().unwrap(), before);
    }
    assert!(b.credential_agent(&key).unwrap().is_none());
    assert!(!c.account_exists(&id).unwrap());
    // A delayed compatible profile can still complete a key-first import.
    a.write(fixtures::ACCOUNT, &id, &profile("apiKey")).unwrap();
    let compatible = export_allowed(&a, page.through, &allowed).unwrap();
    assert_eq!(incoming(&c, compatible, &allowed).unwrap(), 1);
    assert_eq!(c.read(fixtures::ACCOUNT, &id).unwrap(), profile("apiKey"));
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
    let profile = |name: &str| json!({"accountId":id,"name":name,"agent":"fake","auth":"none"});
    let secret = |credential: &str| json!({"credential":credential,"agent":"fake"});
    original
        .write(fixtures::ACCOUNT, &id, &profile("Fixture"))
        .unwrap();
    original
        .write(fixtures::ACCOUNT, &key, &secret("dummy-initial"))
        .unwrap();
    let initial = export_allowed(&original, 0, &allowed).unwrap();
    incoming(&offline, initial.clone(), &allowed).unwrap();

    original.tombstone(fixtures::ACCOUNT, &id).unwrap();
    original.tombstone(fixtures::ACCOUNT, &key).unwrap();
    let removed = export_allowed(&original, 0, &allowed).unwrap();
    assert_eq!(rows(&removed).len(), 1);
    assert_eq!(rows(&removed)[0]["id"], id);

    // Simulate a disconnected machine with much later logical timestamps.
    let tx = offline.transaction().unwrap();
    for _ in 0..100 {
        offline
            .write(fixtures::ACCOUNT, &key, &secret("dummy-rotated"))
            .unwrap();
    }
    tx.commit().unwrap();
    offline
        .write(fixtures::ACCOUNT, &id, &profile("Renamed"))
        .unwrap();
    let renamed = export_allowed(&offline, 0, &allowed).unwrap();
    let highest = rows(&renamed)
        .iter()
        .map(|r| r["stamp"].as_i64().unwrap())
        .max()
        .unwrap();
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
        assert!(replica.read(fixtures::ACCOUNT, &id).is_err());
        assert!(replica.read(fixtures::ACCOUNT, &key).is_err());
        let records = rows(&export_allowed(&replica, 0, &allowed).unwrap());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["id"], id);
        assert_eq!(records[0]["body"], B64.encode("null"));
        change(&replica, "theme", "dark");
        let after = export_allowed(&replica, 0, &allowed).unwrap();
        assert!(
            rows(&after)
                .iter()
                .any(|r| r["kind"] == "preference" && r["stamp"].as_i64().unwrap() > highest)
        );
    }

    // Even in a mixed page, the key cannot survive the profile tombstone.
    let mixed = edit(&removed, |records| {
        records.insert(0, rows(&renamed).remove(0))
    });
    incoming(&offline, mixed, &allowed).unwrap();
    assert_eq!(
        rows(&export_allowed(&offline, 0, &allowed).unwrap()).len(),
        1
    );
    // A stale key on disk must never be relayed beside a removed profile.
    offline
        .write(fixtures::ACCOUNT, &key, &secret("dummy-orphan"))
        .unwrap();
    assert_eq!(
        rows(&export_allowed(&offline, 0, &allowed).unwrap()).len(),
        1
    );
}
