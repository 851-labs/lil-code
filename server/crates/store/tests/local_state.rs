//! Local thread bindings, pending decisions and session recovery.

use miso_store::{Db, kinds};
use serde_json::json;
use std::path::Path;

// Queue belongs to the runtime. Only its presence matters to checkout inheritance.
const QUEUE: kinds::Local<bool> = kinds::Local::new(kinds::private::QUEUE);

fn prompts(db: &Db, turn: &str) -> [bool; 4] {
    [
        db.read_local(kinds::APPROVAL, turn).unwrap().is_some(),
        db.read_local(kinds::DECISION, turn).unwrap().is_some(),
        db.read_local(kinds::QUESTION, turn).unwrap().is_some(),
        db.read_local(kinds::ANSWER, turn).unwrap().is_some(),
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
    db.write_local(kinds::APPROVAL, turn, &approval).unwrap();
    db.write_local(kinds::DECISION, turn, &("a".into(), true))
        .unwrap();
    db.write_local(kinds::QUESTION, turn, &question).unwrap();
    db.write_local(kinds::ANSWER, turn, &("q".into(), vec![]))
        .unwrap();
    assert_eq!(prompts(db, turn), [true; 4]);
}

#[test]
fn inherited_checkout_shares_only_the_binding_and_login_choice() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "checkout test").unwrap();
    let folder = Path::new("local");
    db.write_local(kinds::SOURCE, "parent", &(1, 2)).unwrap();
    db.write_local(kinds::CHECKOUT, "parent", &folder.to_owned())
        .unwrap();
    db.write_local(kinds::CHECKOUT_IDENTITY, "parent", &(1, 3))
        .unwrap();
    db.write_local(kinds::NATIVE_SESSION, "parent", &true)
        .unwrap();
    db.save_session("parent", "local").unwrap();
    db.write_local(QUEUE, "parent", &true).unwrap();
    seed_prompts(&db, "parent");
    db.inherit_checkout("parent", "child").unwrap();
    assert_eq!(db.read_local(kinds::SOURCE, "child").unwrap(), Some((1, 2)));
    assert_eq!(
        db.read_local(kinds::CHECKOUT, "child").unwrap().as_deref(),
        Some(folder)
    );
    assert_eq!(
        db.read_local(kinds::CHECKOUT_IDENTITY, "child").unwrap(),
        Some((1, 3))
    );
    assert_eq!(
        db.read_local(kinds::NATIVE_SESSION, "child").unwrap(),
        Some(true)
    );
    assert_eq!(db.read_local(kinds::SESSION, "child").unwrap(), None);
    assert_eq!(db.read_local(QUEUE, "child").unwrap(), None);
    assert_eq!(prompts(&db, "child"), [false; 4]);

    assert_eq!(db.checkout_users(folder).unwrap(), ["child", "parent"]);
    db.forget_checkout("child").unwrap();
    assert_eq!(db.checkout_users(folder).unwrap(), ["parent"]);
    assert_eq!(
        db.read_local(kinds::CHECKOUT_IDENTITY, "child").unwrap(),
        None
    );
    assert_eq!(db.revision().unwrap(), 0);
}

#[test]
fn turn_cleanup_keeps_other_turns_and_never_touches_shared_history() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "local state test profile").unwrap();
    seed_prompts(&db, "first");
    seed_prompts(&db, "second");
    db.write_local(QUEUE, "first", &true).unwrap();
    let turn = serde_json::from_value(json!({
        "threadId":"t","turnId":"first","ownerId":db.id(),
        "number":1,"access":"none","status":"completed"
    }))
    .unwrap();
    db.write(kinds::TURN, "first", &turn).unwrap();
    let seq = db.revision().unwrap();

    db.clear_prompts("first").unwrap();
    assert_eq!(prompts(&db, "first"), [false; 4]);
    assert_eq!(prompts(&db, "second"), [true; 4]);
    db.clear_all_prompts().unwrap();
    assert_eq!(prompts(&db, "second"), [false; 4]);
    assert_eq!(db.read_local(QUEUE, "first").unwrap(), Some(true));
    assert_eq!(json!(db.read(kinds::TURN, "first").unwrap()), json!(turn));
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
