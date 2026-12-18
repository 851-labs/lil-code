use super::{Delivery, settle, steering};
use crate::db::Db;
use lil_code_protocol::Thread;
use serde_json::{Value, json};

#[test]
fn uncertain_steering_and_the_queue_checkpoint_commit_together() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "synthetic queue fixture").unwrap();
    let thread: Thread = serde_json::from_value(json!({
        "threadId":"thread", "projectId":"project", "ownerId":db.id(),
        "agent":"fake", "title":"test", "location":{"kind":"local"}, "access":"read",
        "turnId":"current", "status":"completed", "updatedAt":0
    }))
    .unwrap();

    // Seed the existing private format, including an entry without attachments.
    let mut queue = json!({
        "items":[{"id":"next","author":"owner","prompt":"follow-up"}], "paused":null
    });
    let mut steer = json!({
        "state":{"turnId":"current","steerId":"input","status":"sending"},
        "author":"owner","prompt":null
    });
    db.remember("queue", &thread.thread_id, &queue).unwrap();
    db.remember("steer", &thread.thread_id, &steer).unwrap();
    let saved = |kind| db.local::<Value>(kind, &thread.thread_id).unwrap().unwrap();

    // A stale worker cannot withdraw another turn's instruction.
    let mut old_turn = thread.clone();
    old_turn.turn_id = "previous".into();
    assert!(!steering::interrupt_pending(&db, &old_turn).unwrap());
    assert_eq!(saved("steer"), steer);

    // A failed completion must not consume either pending request.
    let tx = db.conn.unchecked_transaction().unwrap();
    assert!(!settle(&db, &thread).unwrap());
    tx.rollback().unwrap();
    assert_eq!(saved("queue"), queue);
    assert_eq!(saved("steer"), steer);

    // A successful completion with an unacknowledged steer is ambiguous.
    // Leave the next prompt for explicit resume and reject a late answer.
    let tx = db.conn.unchecked_transaction().unwrap();
    assert!(!settle(&db, &thread).unwrap());
    tx.commit().unwrap();
    queue["paused"] = json!("steer_interrupted");
    steer["state"]["status"] = json!("interrupted");
    assert_eq!(saved("queue"), queue);
    assert_eq!(saved("steer"), steer);
    let late = Delivery {
        id: "input".into(),
        prompt: "late answer".into(),
    };
    assert_eq!(
        late.resolve(&db, &thread, true, 2).unwrap_err().code,
        "stale_turn"
    );
    assert_eq!(
        db.get::<Value>("item", "input").unwrap_err().code,
        "not_found"
    );
}
