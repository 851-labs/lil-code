//! Query projections can be consumed without server implementation types.

use lil_code_protocol::{Access, AttachmentRef, Status, Thread, Turn};
use lil_code_store::Db;
use serde::Deserialize;
use serde_json::json;

#[test]
fn metadata_queries_exclude_credentials_and_deleted_profiles() {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Profile {
        name: String,
    }

    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "metadata fixture").unwrap();
    db.put("account", "p", &json!({"name":"Sample"})).unwrap();
    db.put("account", "old", &()).unwrap();
    db.put(
        "account",
        "credential:p",
        &json!({
            "agent":"fake","credential":"fixture-only-value",
        }),
    )
    .unwrap();

    // Neither the credential nor the tombstone can decode into Profile.
    let profiles = db.account_profiles::<Profile>().unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].name, "Sample");
    assert!(!db.account_exists("old").unwrap());
    assert_eq!(
        db.credential_agent("credential:p").unwrap().as_deref(),
        Some("fake")
    );
    assert!(!db.contains_credential("Sample", None).unwrap());
    assert!(
        db.contains_credential("", Some(b"file: fixture-only-value"))
            .unwrap()
    );
}

#[test]
fn an_attachment_must_belong_to_a_visible_turn_with_matching_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "attachment fixture").unwrap();
    let mut meta: AttachmentRef = serde_json::from_value(json!({
        "attachmentId":"a","projectId":"p","ownerId":"another-device",
        "name":"input.txt","mediaType":"text/plain","byteLength":4
    }))
    .unwrap();
    db.put(
        "item",
        "i",
        &json!({"threadId":"t","turnId":"v","attachments":[meta]}),
    )
    .unwrap();
    db.put(
        "thread",
        "t",
        &json!({"threadId":"t","accountId":"first","projectId":"p"}),
    )
    .unwrap();
    assert!(!db.account_references_attachment("first", &meta).unwrap());
    db.put("turn", "v", &json!({"threadId":"other"})).unwrap();
    assert!(!db.account_references_attachment("first", &meta).unwrap());
    db.put("turn", "v", &json!({"threadId":"t"})).unwrap();
    assert!(db.account_references_attachment("first", &meta).unwrap());
    assert!(!db.account_references_attachment("second", &meta).unwrap());
    meta.name = "different.txt".into();
    assert!(!db.account_references_attachment("first", &meta).unwrap());
}

#[test]
fn history_pages_filter_by_owner_and_status_before_counting_turns() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "history fixture").unwrap();
    let mut thread: Thread = serde_json::from_value(json!({
        "threadId":"t","projectId":"p","ownerId":db.id(),"title":"Sample",
        "agent":"fake","location":{"kind":"local"},"access":"read",
        "turnId":"three","status":"completed","updatedAt":1,
    }))
    .unwrap();
    for (number, id, status, access) in [
        (1, "one", "completed", "none"),
        (2, "two", "failed", "edit"),
        (3, "three", "completed", "read"),
    ] {
        db.put(
            "turn",
            id,
            &json!({
                "threadId":"t","turnId":id,"ownerId":db.id(),"number":number,"status":status,
                "access":access,
            }),
        )
        .unwrap();
    }
    db.put(
        "item",
        "m",
        &json!({
            "threadId":"t","turnId":"three","ownerId":db.id(),"itemId":"m",
            "position":1,"role":"assistant","text":"a\0é",
        }),
    )
    .unwrap();
    let page = db.page(&thread, None, 2).unwrap();
    assert_eq!(page.before, Some(2));
    assert_eq!(page.turns[0].turn_id, "two");
    assert_eq!(page.turns[0].access, Access::Edit);
    assert_eq!(page.items[0].text, "a\0é");
    assert_eq!(db.assistant_text(&thread, 3).unwrap(), ("a\0".into(), true));
    let completed = db.completed_history(&thread, 0, 4, 2).unwrap();
    assert_eq!(completed.before, None);
    assert_eq!(completed.turns[0].turn_id, "one");
    assert_eq!(completed.turns[0].access, Access::None);
    assert_eq!(completed.turns[1].turn_id, "three");
    assert_eq!(completed.turns[1].access, Access::Read);

    thread.owner_id = "another writer".into();
    assert!(db.page(&thread, None, 2).unwrap().turns.is_empty());
    assert_eq!(
        db.assistant_text(&thread, 32).unwrap(),
        (String::new(), false)
    );
    #[cfg(target_pointer_width = "64")]
    for oversized in [i64::MAX as usize, usize::MAX] {
        assert!(db.page(&thread, None, oversized).is_err());
        assert!(db.task_run_page("taskRun:t", "100", oversized).is_err());
    }
}

fn turn(owner_id: String, number: u64, status: Status) -> Turn {
    Turn {
        thread_id: "thread".into(),
        owner_id,
        turn_id: number.to_string(),
        number,
        access: Access::Read,
        status,
        error: None,
    }
}

#[test]
fn replay_cursors_count_only_completed_turns_between_the_branch_and_the_head() {
    let tmp = tempfile::tempdir().unwrap();
    let db = Db::open(&tmp.path().join("profile"), "scripted history").unwrap();
    let thread = serde_json::from_value(json!({
        "threadId":"thread","projectId":"project","ownerId":db.id(),"agent":"claude",
        "title":"test","location":{"kind":"local"},"access":"read",
        "turnId":"7","status":"running","updatedAt":0
    }))
    .unwrap();
    for number in 1..=7 {
        let status = match number {
            3 => Status::Failed,
            5 => Status::Interrupted,
            6 => Status::Cancelled,
            _ => Status::Completed,
        };
        let entry = turn(db.id(), number, status);
        db.put("turn", &entry.turn_id, &entry).unwrap();
    }

    let latest = db.completed_history(&thread, 1, 7, 1).unwrap();
    assert_eq!(latest.turns[0].number, 4);
    assert_eq!(latest.before, Some(4));
    let older = db
        .completed_history(&thread, 1, latest.before.unwrap(), 1)
        .unwrap();
    assert_eq!(older.turns[0].number, 2);
    assert_eq!(older.before, None);
    // The client still sees every attempt in its ordinary history.
    assert_eq!(db.page(&thread, None, 7).unwrap().turns.len(), 7);
}
