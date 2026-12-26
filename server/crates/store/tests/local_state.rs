//! Local thread bindings, pending decisions and session recovery.

use miso_store::{Db, kinds};
use serde_json::json;
use std::path::Path;

// Queue belongs to the runtime. Only its presence matters to checkout inheritance.
const QUEUE: kinds::Local<bool> = kinds::Local::new(kinds::private::QUEUE);

fn prompts(db: &Db, turn: &str) -> [bool; 4] {
    [
        db.local(kinds::APPROVAL, turn).unwrap().is_some(),
        db.local(kinds::DECISION, turn).unwrap().is_some(),
        db.local(kinds::QUESTION, turn).unwrap().is_some(),
        db.local(kinds::ANSWER, turn).unwrap().is_some(),
    ]
}

fn seed_prompts(db: &Db, turn: &str) {
    let approval = serde_json::from_value(json!({
        "threadId":"t", "turnId":turn, "approvalId":"a", "agent":"fake",
        "cwd":"local", "action":{}, "scope":"once", "choices":[], "expiresAt":1
    }))
    .unwrap();
    let question = serde_json::from_value(json!({
        "threadId":"t", "turnId":turn, "questionId":"q", "fields":[], "expiresAt":1
    }))
    .unwrap();
    db.remember(kinds::APPROVAL, turn, &approval).unwrap();
    db.remember(kinds::DECISION, turn, &("a".into(), true))
        .unwrap();
    db.remember(kinds::QUESTION, turn, &question).unwrap();
    db.remember(kinds::ANSWER, turn, &("q".into(), vec![]))
        .unwrap();
    assert_eq!(prompts(db, turn), [true; 4]);
}

#[test]
fn inherited_checkout_shares_only_the_binding_and_login_choice() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "checkout test").unwrap();
    let folder = Path::new("local");
    db.save_checkout("parent", folder, (1, 2), Some((1, 3)))
        .unwrap();
    assert!(db.pin_native_session("parent", true).unwrap());
    db.save_session("parent", "local").unwrap();
    db.remember(QUEUE, "parent", &true).unwrap();
    seed_prompts(&db, "parent");
    db.inherit_checkout("parent", "child").unwrap();
    let binding = db.thread_binding("child").unwrap();
    assert_eq!(binding.source, Some((1, 2)));
    assert_eq!(binding.path.as_deref(), Some(folder));
    assert_eq!(binding.identity, Some((1, 3)));
    assert_eq!(db.native_session("child").unwrap(), Some(true));
    assert_eq!(db.session_handle("child").unwrap(), None);
    assert!(!db.pin_native_session("child", false).unwrap());
    assert!(db.inherit_checkout("parent", "child").is_err());
    assert_eq!(db.local(QUEUE, "child").unwrap(), None);
    assert_eq!(prompts(&db, "child"), [false; 4]);

    assert_eq!(db.checkout_users(folder).unwrap(), ["child", "parent"]);
    db.forget_checkout("child").unwrap();
    assert_eq!(db.checkout_users(folder).unwrap(), ["parent"]);
    let detached = db.thread_binding("child").unwrap();
    assert_eq!(detached.path, None);
    assert_eq!(detached.identity, None);
    assert_eq!(detached.source, Some((1, 2)));
    assert_eq!(db.native_session("child").unwrap(), Some(true));
    db.restore_checkout("child", folder, (1, 3)).unwrap();
    assert!(db.restore_checkout("child", folder, (1, 4)).is_err());
    assert_eq!(db.revision().unwrap(), 0);
}

#[test]
fn turn_cleanup_keeps_other_turns_and_never_touches_shared_history() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "local state test profile").unwrap();
    seed_prompts(&db, "first");
    seed_prompts(&db, "second");
    db.remember(QUEUE, "first", &true).unwrap();
    let turn = serde_json::from_value(json!({
        "threadId":"t","turnId":"first","ownerId":db.id(),
        "number":1,"access":"none","status":"completed","startedAt":1,"finishedAt":2
    }))
    .unwrap();
    db.put(kinds::TURN, "first", &turn).unwrap();
    let seq = db.revision().unwrap();

    db.clear_prompts("first").unwrap();
    assert_eq!(prompts(&db, "first"), [false; 4]);
    assert_eq!(prompts(&db, "second"), [true; 4]);
    db.clear_all_prompts().unwrap();
    assert_eq!(prompts(&db, "second"), [false; 4]);
    assert_eq!(db.local(QUEUE, "first").unwrap(), Some(true));
    assert_eq!(json!(db.get(kinds::TURN, "first").unwrap()), json!(turn));
    assert_eq!(db.revision().unwrap(), seq);
}

#[test]
fn login_recovery_is_local_to_the_thread_and_consumed_on_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open(&tmp.path().join("profile"), "session fixture").unwrap();
    db.login_rejected("source", 1).unwrap();
    db.inherit_checkout("source", "branch").unwrap();
    assert!(db.resume_session("branch", 2).is_err());
    assert!(db.resume_session("source", 3).is_err());
    let tx = db.transaction().unwrap();
    assert_eq!(db.resume_session("source", 2).unwrap(), None);
    tx.rollback().unwrap();
    let tx = db.transaction().unwrap();
    assert_eq!(db.resume_session("source", 2).unwrap(), None);
    tx.commit().unwrap();
    assert!(db.resume_session("source", 2).is_err());
}

#[test]
fn revoked_client_ids_and_hashes_stay_reserved() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "grant fixture").unwrap();
    let grant = |id: &str, scope: &str| miso_protocol::Grant {
        client_id: id.into(),
        scopes: vec!["read".into(), scope.into()],
        project_id: Some("p".into()),
        account_id: None,
    };
    db.issue_client(&[1; 32], &grant("files", "fileRead"))
        .unwrap();
    db.issue_client(&[2; 32], &grant("reader", "organize"))
        .unwrap();
    assert_eq!(
        db.client_by_hash(&[1; 32]).unwrap().unwrap().client_id,
        "files"
    );
    db.revoke_checkout_grants("p").unwrap();
    assert!(db.client_by_id("files").unwrap().is_none());
    assert!(db.client_by_hash(&[1; 32]).unwrap().is_none());
    assert!(db.client_by_id("reader").unwrap().is_some());
    db.revoke_client("files").unwrap();
    assert_eq!(db.revoke_client("unknown").unwrap_err().code, "not_found");
    assert!(db.issue_client(&[3; 32], &grant("files", "read")).is_err());
    assert!(db.issue_client(&[1; 32], &grant("new", "read")).is_err());
    db.record_upload("reader", "file").unwrap();
    db.record_upload("reader", "file").unwrap();
    assert!(db.uploaded_by("reader", "file").unwrap());
    assert!(!db.uploaded_by("files", "file").unwrap());
}

#[test]
fn delegation_has_one_parent_per_child_and_keeps_launch_order() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "delegation fixture").unwrap();
    let thread = |id: &str, turn: &str| {
        serde_json::from_value(json!({
            "threadId":id, "ownerId":db.id(), "title":id, "agent":"fake",
            "location":{"kind":"local"}, "access":"none", "turnId":turn,
            "status":"running", "updatedAt":1
        }))
        .unwrap()
    };
    let parent = thread("parent", "start");
    let first = thread("z", "one");
    let second = thread("a", "two");
    assert!(db.attach_subagent(&parent, &first, 2).unwrap());
    assert!(db.attach_subagent(&parent, &second, 2).unwrap());
    assert!(db.is_subagent("z").unwrap());
    assert!(
        !db.attach_subagent(&parent, &thread("b", "three"), 2)
            .unwrap()
    );
    let other = thread("other", "next");
    assert!(
        db.attach_subagent(&other, &thread("z", "three"), 2)
            .is_err()
    );
    assert!(db.attach_subagent(&other, &thread("b", "two"), 2).is_err());
    let children = db.subagents("parent", "start").unwrap();
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].thread_id, "z");
    assert_eq!(children[1].turn_id, "two");
    assert!(db.subagents("other", "start").is_err());
}

#[test]
fn pruning_uses_patch_sequence_and_keeps_signed_reviews() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "checkpoint fixture").unwrap();
    for id in ["z", "a"] {
        let patch = serde_json::from_value(json!({
            "threadId":"t","turnId":id,"ownerId":db.id(),"files":[],
            "preexisting":[],"available":true,"omitted":false
        }))
        .unwrap();
        db.put(kinds::PATCH, id, &patch).unwrap();
    }
    // Save out of order so neither insertion order nor ID decides retention.
    db.save_checkpoint("a", &"latest", 1).unwrap();
    db.save_checkpoint("z", &"earliest", 1).unwrap();
    assert_eq!(db.checkpoint::<String>("z").unwrap(), None);
    assert_eq!(
        db.checkpoint::<String>("a").unwrap().as_deref(),
        Some("latest")
    );
    assert_eq!(db.list(kinds::PATCH).unwrap().len(), 2);
}
