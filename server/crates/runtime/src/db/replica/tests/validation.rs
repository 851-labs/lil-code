//! Server-owned validators and store-owned identity checks must both run.

use super::{active, change, edit, export_allowed, incoming, open, preference, rows};
use crate::db::replica::RULES;
use lil_code_protocol::{Item, Patch};
use lil_code_store::replica::Validators;
use serde_json::{Value, json};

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
        &json!({"threadId":"t","turnId":"u","ownerId":a.id(),"number":1,"access":"read","status":"completed"}),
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
    let after = b.revision().unwrap();
    b.put("title", "t", &"Renamed on another host").unwrap();
    incoming(&a, export_allowed(&b, after, &allowed).unwrap(), &allowed).unwrap();
    assert_eq!(
        a.get::<String>("title", "t").unwrap(),
        "Renamed on another host"
    );
    assert_eq!(a.get::<Value>("thread", "t").unwrap(), thread(a.id()));
    b.put("thread", "t", &thread(a.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    b.put("thread", "t", &thread(b.id())).unwrap();
    assert!(incoming(&a, export_allowed(&b, 0, &allowed).unwrap(), &allowed).is_err());
    let after = b.revision().unwrap();
    b.put(
        "turn",
        "u2",
        &json!({"threadId":"t","turnId":"u2","ownerId":b.id(),"number":2,"access":"read","status":"completed"}),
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
    // Emulate a legacy sender that allowed this particular sensitive file.
    let old_rules = Validators {
        safe_patch: |_, patch| Ok(patch.turn_id == "old"),
        ..RULES
    };
    let old_page = lil_code_store::replica::export_allowed(&a, 0, &allowed, &old_rules).unwrap();
    let legacy = rows(&old_page).remove(0);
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
    let page = export_allowed(&a, 0, &allowed).unwrap();
    assert_eq!(page.through, a.revision().unwrap());
    assert_eq!(rows(&page).len(), 1);
    assert_eq!(rows(&page)[0]["kind"], "preference");
    // Simulate an older client that still exports a signed sensitive patch.
    let page = edit(&page, |records| records.insert(0, legacy));
    assert_eq!(incoming(&b, page, &allowed).unwrap(), 1);
    assert!(b.get::<Patch>("patch", "old").is_err());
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
    a.put("pin", "thread", &true).unwrap();
    let send = |owner: &str, events: Value| {
        a.put(
            "interaction",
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
        a.put(
            "item",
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
