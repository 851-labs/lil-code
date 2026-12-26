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
    a.write(fixtures::THREAD, "t", &thread(a.id())).unwrap();
    a.write(
        fixtures::TURN,
        "u",
        &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"number":1,"access":"read","status":"completed"}),
    )
    .unwrap();
    a.write(fixtures::ITEM, "m", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"itemId":"m","position":1,"role":"tool","text":"result"})).unwrap();
    a.write(fixtures::PATCH, "u", &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"files":[],"preexisting":[],"available":true})).unwrap();
    a.write(kinds::PIN, "t", &true).unwrap();
    a.write(kinds::ORGANIZATION, "t", &false).unwrap();
    assert_eq!(
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed).unwrap(),
        6
    );
    assert_eq!(b.read(kinds::ITEM, "m").unwrap().text, "result");
    let after = b.revision().unwrap();
    b.write(kinds::TITLE, "t", &"Renamed on another host".to_owned())
        .unwrap();
    incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).unwrap();
    assert_eq!(
        a.read(kinds::TITLE, "t").unwrap(),
        "Renamed on another host"
    );
    assert_eq!(a.read(fixtures::THREAD, "t").unwrap(), thread(a.id()));
    b.write(fixtures::THREAD, "t", &thread(a.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    b.write(fixtures::THREAD, "t", &thread(b.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    let after = b.revision().unwrap();
    b.write(
        fixtures::TURN,
        "u2",
        &json!({"threadId":"t","turnId":"u2","ownerId":b.id(),"number":2,"access":"read","status":"completed"}),
    )
    .unwrap();
    assert!(incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).is_err());
    assert!(a.read(fixtures::TURN, "u2").is_err());
    let mut local = thread(b.id());
    local["path"] = json!("/private/fixture");
    b.write(fixtures::THREAD, "t", &local).unwrap();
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
        a.write(fixtures::PATCH, id, &patch).unwrap();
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
    a.write_local(kinds::CHECKOUT, "thread", &root).unwrap();
    a.write_local(
        kinds::CHECKOUT_IDENTITY,
        "thread",
        &crate::projects::checkout::identity(&root).unwrap(),
    )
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
    assert!(b.read(kinds::PATCH, "old").is_err());
    assert_eq!(preference(&b, "theme"), "dark");
    assert_eq!(rows(&export_allowed(&b, 0, &allowed).unwrap()).len(), 1);
}

#[test]
fn interaction_events_and_their_claimed_signer_are_checked_independently() {
    let dir = tempfile::tempdir().unwrap();
    let a = open(&dir, "author");
    let b = open(&dir, "reader");
    let founder = a.id();
    let allowed = active(&founder, &[&a, &b]);
    a.write(kinds::PIN, "thread", &true).unwrap();
    let send = |owner: &str, events: Value| {
        a.write(
            fixtures::INTERACTION,
            "turn",
            &json!({
                "ownerId":owner,"threadId":"thread","turnId":"turn","events":events,
            }),
        )
        .unwrap();
        incoming(&b, export_allowed(&a, 0, &allowed).unwrap(), &allowed)
    };
    let end = json!({"kind":"toolEnded","toolId":"tool","outcome":"completed"});
    let start = json!({"kind":"toolStarted","toolId":"tool","tool":"read"});
    assert_eq!(
        send(&founder, json!([end])).unwrap_err().message,
        "Invalid interaction"
    );
    assert_eq!(
        send(&b.id(), json!([start, end])).unwrap_err().code,
        "forbidden"
    );
    assert_eq!(b.revision().unwrap(), 0);
    assert_eq!(send(&founder, json!([start, end])).unwrap(), 2);
}

#[test]
fn a_signed_item_cannot_attach_files_to_an_assistant_response() {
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
        a.write(
            fixtures::ITEM,
            "item",
            &json!({
                "ownerId":founder,"threadId":"thread","turnId":"turn","itemId":"item",
                "position":1,"text":"input","role":role,"attachments":[attachment],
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
