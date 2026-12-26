use super::{Inbox, Queue, advance, authorize_run, settle, steering};
use crate::db::fixtures;
use crate::{App, Providers, db::Db};
use futures_util::FutureExt;
use miso_protocol::{Access, Grant, Status, Thread};
use miso_store::kinds;
use serde_json::{Value, json};

// Check the stored JSON, including missing optional fields.
const QUEUE: kinds::Local<Value> = kinds::Local::new("queue");
const STEER: kinds::Local<Value> = kinds::Local::new("steer");

fn fixture(owner: &str) -> Thread {
    serde_json::from_value(json!({
        "threadId":"thread", "projectId":"project", "ownerId":owner,
        "agent":"fake", "title":"test", "location":{"kind":"local"}, "access":"read",
        "turnId":"current", "status":"completed", "updatedAt":0
    }))
    .unwrap()
}

#[test]
fn uncertain_steering_and_the_queue_checkpoint_commit_together() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "synthetic queue fixture").unwrap();
    let thread = fixture(&db.id());

    // Seed the private format, including an entry without attachments.
    let mut queue = json!({
        "items":[{"id":"next","author":"owner","access":"read","prompt":"follow-up"}], "paused":null
    });
    let mut steer = json!({
        "state":{"turnId":"current","steerId":"input","status":"sending"},
        "author":"owner","access":"read","prompt":null
    });
    db.write_local(QUEUE, &thread.thread_id, &queue).unwrap();
    db.write_local(STEER, &thread.thread_id, &steer).unwrap();
    let saved = |kind| db.read_local(kind, &thread.thread_id).unwrap().unwrap();

    // A stale worker cannot withdraw another turn's instruction.
    let mut old_turn = thread.clone();
    old_turn.turn_id = "previous".into();
    assert!(!steering::interrupt_pending(&db, &old_turn).unwrap());
    assert_eq!(saved(STEER), steer);

    // A failed completion must not consume either pending request.
    let tx = db.transaction().unwrap();
    assert!(!settle(&db, &thread).unwrap());
    tx.rollback().unwrap();
    assert_eq!(saved(QUEUE), queue);
    assert_eq!(saved(STEER), steer);

    // A successful completion with an unacknowledged steer is ambiguous.
    // Leave the next prompt for explicit resume and reject a late answer.
    let tx = db.transaction().unwrap();
    assert!(!settle(&db, &thread).unwrap());
    tx.commit().unwrap();
    queue["paused"] = json!("steer_interrupted");
    steer["state"]["status"] = json!("interrupted");
    assert_eq!(saved(QUEUE), queue);
    assert_eq!(saved(STEER), steer);
    assert_eq!(
        steering::resolve(&db, &thread, "input", Some("late answer".into()), 2)
            .unwrap_err()
            .code,
        "stale_turn"
    );
    assert_eq!(
        db.read(fixtures::ITEM, "input").unwrap_err().code,
        "not_found"
    );
}

#[test]
fn scoped_provider_run_needs_the_exact_account_and_all_requested_file_permissions() {
    let mut thread = fixture("owner");
    thread.agent = "codex".into();
    thread.account_id = Some("account".into());
    let mut grant = Grant {
        client_id: "client".into(),
        scopes: vec!["run".into()],
        project_id: thread.project_id.clone(),
        account_id: thread.account_id.clone(),
    };
    let allowed = |thread: &Thread, grant: &Grant| authorize_run(grant, thread).is_ok();
    thread.access = Access::None;
    assert!(allowed(&thread, &grant));
    thread.access = Access::Read;
    assert!(!allowed(&thread, &grant));
    grant.scopes.push("fileRead".into());
    assert!(allowed(&thread, &grant));
    thread.access = Access::Edit;
    assert!(!allowed(&thread, &grant));
    grant.scopes.push("fileWrite".into());
    assert!(allowed(&thread, &grant));
    grant.scopes.retain(|scope| scope != "fileRead");
    assert!(!allowed(&thread, &grant));
    grant.scopes.push("fileRead".into());
    grant.account_id = Some("other".into());
    assert!(!allowed(&thread, &grant));
    grant.account_id = None;
    assert!(!allowed(&thread, &grant));
    grant.scopes = vec!["pairedRun".into()];
    assert!(!allowed(&thread, &grant));
    grant.scopes.push("run".into());
    assert!(allowed(&thread, &grant));
    thread.access = Access::None;
    thread.project_id = None;
    assert!(!allowed(&thread, &grant));
}

#[tokio::test]
async fn permission_change_rejects_pending_steering_and_preserves_the_paused_head() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "synthetic queue fixture").unwrap();
    let mut thread = fixture(&db.id());
    thread.status = Status::Running;
    db.write(kinds::THREAD, &thread.thread_id, &thread).unwrap();
    let app = App::new(db, Providers::default(), None, [0; 32]);
    for method in ["turn.steer", "queue.add"] {
        app.execute(
            app.owner,
            method,
            json!({
                "requestId":method,"threadId":thread.thread_id,
                "turnId":thread.turn_id,"prompt":"submitted under read access"
            }),
        )
        .unwrap();
    }

    // Simulate a changed policy while both requests are awaiting delivery.
    // Even a new inbox for this turn cannot silently upgrade either prompt.
    thread.access = Access::Edit;
    app.lock()
        .unwrap()
        .write(kinds::THREAD, &thread.thread_id, &thread)
        .unwrap();
    let mut inbox = Inbox::new(&app, &thread);
    assert!(inbox.next().now_or_never().is_none());
    let db = app.lock().unwrap();
    let steer = db.read_local(STEER, &thread.thread_id).unwrap().unwrap();
    assert_eq!(steer["state"]["status"], "rejected");
    assert!(steer["prompt"].is_null());

    thread.status = Status::Completed;
    db.write(kinds::THREAD, &thread.thread_id, &thread).unwrap();
    assert!(settle(&db, &thread).unwrap());
    advance(&app, &db, &thread);
    let queue = Queue::get(&db, &thread.thread_id).unwrap();
    assert_eq!(queue.paused.as_deref(), Some("stale_queue"));
    assert_eq!(queue.items.len(), 1);
    assert_eq!(queue.items[0].access, Access::Read);
    assert!(db.list(kinds::TURN).unwrap().is_empty());
}
