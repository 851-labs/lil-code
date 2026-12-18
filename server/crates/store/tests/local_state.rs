//! Local thread bindings, pending decisions and session recovery.

use lil_code_store::Db;
use std::path::Path;

#[test]
fn inherited_checkout_shares_only_the_binding_and_login_choice() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "checkout test").unwrap();
    let shared = ["source", "checkout", "checkoutIdentity", "nativeSession"];
    let private = [
        "session", "approval", "decision", "question", "answer", "queue",
    ];
    for kind in shared.into_iter().chain(private) {
        db.remember(kind, "parent", &"local").unwrap();
    }
    db.inherit_checkout("parent", "child").unwrap();
    for kind in shared {
        assert_eq!(
            db.local::<String>(kind, "child").unwrap().as_deref(),
            Some("local")
        );
    }
    for kind in private {
        assert_eq!(db.local::<String>(kind, "child").unwrap(), None);
    }

    let folder = Path::new("local");
    assert_eq!(db.checkout_users(folder).unwrap(), ["child", "parent"]);
    db.forget_checkout("child").unwrap();
    assert_eq!(db.checkout_users(folder).unwrap(), ["parent"]);
    assert_eq!(
        db.local::<String>("checkoutIdentity", "child").unwrap(),
        None
    );
    assert_eq!(db.revision().unwrap(), 0);
}

#[test]
fn turn_cleanup_keeps_other_turns_and_never_touches_shared_history() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "local state test profile").unwrap();
    let kinds = ["approval", "decision", "question", "answer"];
    for kind in kinds {
        db.remember(kind, "first", &true).unwrap();
        db.remember(kind, "second", &true).unwrap();
    }
    db.remember("queue", "first", &true).unwrap();
    db.put("turn", "first", &true).unwrap();
    let seq = db.revision().unwrap();

    db.clear_prompts("first").unwrap();
    for kind in kinds {
        assert_eq!(db.local::<bool>(kind, "first").unwrap(), None);
        assert_eq!(db.local::<bool>(kind, "second").unwrap(), Some(true));
    }
    db.clear_all_prompts().unwrap();
    for kind in kinds {
        assert_eq!(db.local::<bool>(kind, "second").unwrap(), None);
    }
    assert_eq!(db.local::<bool>("queue", "first").unwrap(), Some(true));
    assert!(db.get::<bool>("turn", "first").unwrap());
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
