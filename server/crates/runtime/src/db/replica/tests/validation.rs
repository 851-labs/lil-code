//! Server-owned validators and store-owned identity checks must both run.

use super::{active, change, edit, export_allowed, incoming, open, preference, rows};
use crate::db::fixtures;
use crate::db::replica::RULES;
use miso_store::kinds;
use miso_store::replica::Validators;
use serde_json::{Value, json};

#[test]
fn thread_ids_and_child_records_belong_to_their_original_owner() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "owner");
    let b = open(&dir, "other");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let thread = |owner: String| json!({"threadId":"t","ownerId":owner,"projectId":"p","title":"Test","turnId":"u","agent":"fake","location":{"kind":"local"},"access":"read","status":"completed","updatedAt":1});
    a.put(fixtures::THREAD, "t", &thread(a.id())).unwrap();
    a.put(
        fixtures::TURN,
        "u",
        &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"number":1,"access":"read","status":"completed","startedAt":1,"finishedAt":2}),
    )
    .unwrap();
    a.put(fixtures::ENTRY, "m", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"entryId":"m","position":1,"kind":"message","role":"user","text":"result"})).unwrap();
    a.put(fixtures::PATCH, "u", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"files":[],"preexisting":[],"available":true})).unwrap();
    a.put(kinds::PIN, "t", &true).unwrap();
    a.put(kinds::ORGANIZATION, "t", &false).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
        6
    );
    assert_eq!(
        b.get(kinds::ENTRY, "m").unwrap().message().unwrap().text,
        "result"
    );
    let after = b.revision().unwrap();
    b.put(kinds::TITLE, "t", &"Renamed on another host".to_owned())
        .unwrap();
    incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).unwrap();
    assert_eq!(a.get(kinds::TITLE, "t").unwrap(), "Renamed on another host");
    assert_eq!(a.get(fixtures::THREAD, "t").unwrap(), thread(a.id()));
    b.put(fixtures::THREAD, "t", &thread(a.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    b.put(fixtures::THREAD, "t", &thread(b.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    let after = b.revision().unwrap();
    b.put(
        fixtures::TURN,
        "u2",
        &json!({"threadId":"t","turnId":"u2","ownerId":b.id(),"number":2,"access":"read","status":"completed","startedAt":1,"finishedAt":2}),
    )
    .unwrap();
    assert!(incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).is_err());
    assert!(a.get(fixtures::TURN, "u2").is_err());
    let mut local = thread(b.id());
    local["path"] = json!("/private/fixture");
    b.put(fixtures::THREAD, "t", &local).unwrap();
    assert!(export_allowed(&b, 0, &allowed).is_err());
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
        a.put(fixtures::PATCH, id, &patch).unwrap();
    };
    export_old("old", ".env");
    // Emulate a legacy sender that allowed this particular sensitive file.
    let old_rules = Validators {
        safe_patch: |_, patch| Ok(patch.turn_id == "old"),
        ..RULES
    };
    let old_page = miso_store::replica::export_allowed(&a, 0, &allowed, &old_rules).unwrap();
    let legacy = rows(&old_page).remove(0);
    let root = temp.path().join("checkout");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("single"), "test").unwrap();
    std::fs::hard_link(root.join("single"), temp.path().join("alias")).unwrap();
    let identity = crate::projects::checkout::identity(&root).unwrap();
    a.save_checkout("thread", &root, identity, Some(identity))
        .unwrap();
    export_old("alias", "single");
    change(&a, "theme", "dark");
    let page = export_allowed(&a, 0, &allowed).unwrap();
    assert_eq!(page.through, a.revision().unwrap());
    assert_eq!(rows(&page).len(), 1);
    assert_eq!(rows(&page)[0]["kind"], "preference");
    // Simulate an older client that still exports a signed sensitive patch.
    let page = edit(&page, |records| records.insert(0, legacy));
    assert_eq!(incoming(&b, page, &allowed).unwrap(), 1);
    assert!(b.get(kinds::PATCH, "old").is_err());
    assert_eq!(preference(&b, "theme"), "dark");
    assert_eq!(rows(&export_allowed(&b, 0, &allowed).unwrap()).len(), 1);
}

#[test]
fn entry_links_and_states_are_checked_across_out_of_order_pages() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "author");
    let b = open(&dir, "reader");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let send = |id: &str, body: Value| {
        let cursor = a.revision().unwrap();
        a.put(fixtures::ENTRY, id, &body).unwrap();
        incoming(&b, export_allowed(&a, cursor, &allowed).unwrap(), &allowed)
    };
    let tool = json!({"ownerId":founder,"threadId":"thread","turnId":"turn","entryId":"tool","position":2,
        "kind":"tool","call":{"type":"read","path":null},"state":"running","output":null});
    // Bad tool details reject the entire page, including unrelated changes.
    let mut invalid = tool.clone();
    invalid["call"] = json!({"type":"command","command":"test","exitCode":0});
    a.put(kinds::PIN, "thread", &true).unwrap();
    a.put(fixtures::ENTRY, "tool", &invalid).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed)
            .unwrap_err()
            .message,
        "Invalid interaction"
    );
    assert_eq!(b.revision().unwrap(), 0);
    let mut forged = tool.clone();
    forged["ownerId"] = json!(b.id());
    assert_eq!(send("tool", forged).unwrap_err().code, "forbidden");
    assert_eq!(b.revision().unwrap(), 0);
    a.put(fixtures::ENTRY, "tool", &tool).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
        2
    );
    for (key, value) in [
        ("entryId", json!("duplicate")),
        ("threadId", json!("wrong")),
        ("turnId", json!("other")),
        ("position", json!(3)),
        ("call", json!({"type":"other"})),
    ] {
        let mut bad = tool.clone();
        bad[key] = value;
        assert!(send(bad["entryId"].as_str().unwrap(), bad.clone()).is_err());
    }
    let mut finished = tool.clone();
    finished["state"] = json!("completed");
    assert_eq!(send("tool", finished).unwrap(), 1);
    assert!(send("tool", tool).is_err());
    let mut plan = json!({"ownerId":founder,"threadId":"thread","turnId":"turn","entryId":"tool","position":2,"kind":"plan","steps":[],"explanation":null});
    assert!(send("tool", plan.clone()).is_err());
    plan["position"] = json!(3);
    plan["entryId"] = json!("plan");
    assert_eq!(send("plan", plan.clone()).unwrap(), 1);
    for thread in ["wrong", "thread"] {
        let cursor = a.revision().unwrap();
        a.put(fixtures::TURN,"turn",&json!({"threadId":thread,"turnId":"turn","ownerId":founder,"number":1,"access":"read","status":"completed","startedAt":1,"finishedAt":2})).unwrap();
        assert_eq!(
            incoming(&b, export_allowed(&a, cursor, &allowed).unwrap(), &allowed).is_ok(),
            thread == "thread"
        );
    }
    plan["explanation"] = json!("after the turn");
    assert!(send("plan", plan).is_err());
    let cursor = a.revision().unwrap();
    a.put(fixtures::TURN,"turn",&json!({"threadId":"thread","turnId":"turn","ownerId":founder,"number":1,"access":"read","status":"running","startedAt":1,"finishedAt":null})).unwrap();
    assert!(incoming(&b, export_allowed(&a, cursor, &allowed).unwrap(), &allowed).is_err());
}

#[test]
fn a_signed_entry_cannot_attach_files_to_an_assistant_response() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "author");
    let b = open(&dir, "reader");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let attachment = json!({
        "attachmentId":"0".repeat(64),"ownerId":founder,"projectId":crate::uid(),
        "name":"input.txt","mediaType":"text/plain","byteLength":4,
    });
    let send = |role: &str| {
        a.put(
            fixtures::ENTRY,
            "item",
            &json!({
                "ownerId":founder,"threadId":"thread","turnId":"turn","entryId":"item",
                "kind":"message","position":1,"text":"input","role":role,"attachments":[attachment],
            }),
        )
        .unwrap();
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed)
    };
    assert_eq!(
        send("assistant").unwrap_err().message,
        "Invalid or oversized attachment"
    );
    assert_eq!(b.revision().unwrap(), 0);
    assert_eq!(send("user").unwrap(), 1);
}

#[test]
fn terminal_turn_can_arrive_before_both_versions_of_a_tool() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "author");
    let b = open(&dir, "reader");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    let mut tool = json!({"ownerId":founder,"threadId":"t","turnId":"u","entryId":"tool","position":2,
        "kind":"tool","call":{"type":"other"},"state":"running","output":null});
    a.put(fixtures::ENTRY, "tool", &tool).unwrap();
    let start = export_allowed(&a, 0, &allowed).unwrap();
    let cursor = a.revision().unwrap();
    tool["state"] = json!("failed");
    a.put(fixtures::ENTRY, "tool", &tool).unwrap();
    let end = export_allowed(&a, cursor, &allowed).unwrap();
    let cursor = a.revision().unwrap();
    a.put(
        fixtures::TURN,
        "u",
        &json!({
            "threadId":"t","turnId":"u","ownerId":founder,"number":1,"access":"none",
            "status":"completed","startedAt":1,"finishedAt":2
        }),
    )
    .unwrap();
    a.put(
        fixtures::THREAD,
        "t",
        &json!({
            "threadId":"t","turnId":"u","ownerId":founder,"agent":"fake","title":"Fixture",
            "location":{"kind":"local"},"access":"none","status":"completed","updatedAt":2
        }),
    )
    .unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, cursor, &allowed).unwrap(), &allowed).unwrap(),
        2
    );
    let thread = b.get(kinds::THREAD, "t").unwrap();
    let state = || json!(b.page(&thread, None, 1).unwrap().entries)[0]["state"].clone();
    assert_eq!(incoming(&b, start, &allowed).unwrap(), 1);
    assert_eq!(state(), "interrupted");
    assert_eq!(incoming(&b, end, &allowed).unwrap(), 1);
    assert_eq!(state(), "failed");
}
