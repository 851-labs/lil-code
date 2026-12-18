//! Verify the history page selected for Claude replay before formatting it.
use lil_code_protocol::{Status, Turn};
use serde_json::json;

fn turn(number: u64, status: Status) -> Turn {
    Turn {
        thread_id: "thread".into(),
        owner_id: "local".into(),
        turn_id: number.to_string(),
        number,
        status,
        error: None,
    }
}

#[test]
fn replay_cursors_count_only_completed_turns_between_the_branch_and_the_head() {
    let tmp = tempfile::tempdir().unwrap();
    let db = crate::db::Db::open(&tmp.path().join("profile"), "scripted history").unwrap();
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
        let mut entry = turn(number, status);
        entry.owner_id = db.id();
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
