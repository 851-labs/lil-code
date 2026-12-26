//! Query projections can be consumed without server implementation types.

use miso_protocol::{Access, AttachmentRef, Grant, Status, Thread, ThreadsQuery, Turn};
use miso_store::Db;
use miso_store::kinds;
use serde::Deserialize;
use serde_json::{Value, json};

// Query fixtures include partial rows that must be filtered before decoding.
const ACCOUNT: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::ACCOUNT);
const THREAD: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::THREAD);
const ENTRY: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::ENTRY);
const TURN: kinds::Shared<Value> = kinds::Shared::new(kinds::wire::TURN);

#[test]
fn metadata_queries_exclude_credentials_and_deleted_profiles() {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Profile {
        name: String,
    }

    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "metadata fixture").unwrap();
    db.put(ACCOUNT, "p", &json!({"name":"Sample"})).unwrap();
    db.tombstone(ACCOUNT, "old").unwrap();
    db.put(
        ACCOUNT,
        "credential:p",
        &json!({
            "agent":"fake","credential":"fixture-only-value",
        }),
    )
    .unwrap();

    // Neither the credential nor the tombstone can decode into Profile.
    let profiles = db
        .account_profiles(kinds::Shared::<Profile>::new(kinds::wire::ACCOUNT))
        .unwrap();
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
fn summaries_filter_before_decoding_and_only_join_eligible_local_paths() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "summary fixture").unwrap();
    let local = db.id();
    for (id, account, project, owner, access) in [
        ("a", "one", Some("p"), local.as_str(), "read"),
        ("b", "two", Some("p"), local.as_str(), "edit"),
        ("c", "one", Some("p"), "remote", "read"),
        ("d", "one", Some("p"), local.as_str(), "none"),
        ("e", "one", None, local.as_str(), "none"),
    ] {
        let row = json!({
            "threadId":id, "projectId":project, "ownerId":owner, "title":id,
            "accountId":account, "agent":"fake", "location":{"kind":"local"},
            "access":access, "turnId":"v", "status":"completed", "updatedAt":42
        });
        db.put(THREAD, id, &row).unwrap();
        db.save_checkout(
            id,
            std::path::Path::new(&format!("checkout-{id}")),
            (1, 2),
            Some((1, 2)),
        )
        .unwrap();
    }
    db.put(kinds::PIN, "d", &true).unwrap();
    db.put(kinds::ORGANIZATION, "b", &true).unwrap();
    let mut grant = Grant {
        client_id: "reader".into(),
        project_id: None,
        account_id: None,
        scopes: vec!["read".into()],
    };
    let list = |grant: &Grant, project: Option<&str>, include_archived| {
        db.thread_summaries(
            grant,
            &ThreadsQuery {
                project_id: project.map(str::to_owned),
                include_archived,
            },
        )
        .unwrap()
        .into_iter()
        .map(|t| (t.thread_id, t.path))
        .collect::<Vec<_>>()
    };
    let expected = vec![
        ("d".into(), None),
        ("a".into(), Some("checkout-a".into())),
        ("c".into(), None),
        ("e".into(), None),
    ];
    assert_eq!(list(&grant, None, false), expected);
    assert_eq!(list(&grant, Some("p"), false), expected[..3]);
    assert_eq!(
        list(&grant, Some("p"), true)[2],
        ("b".into(), Some("checkout-b".into()))
    );

    // The row has valid JSON but cannot decode as a Thread. It belongs to
    // another account and must never enter the reader's result set.
    db.put(
        THREAD,
        "hidden",
        &json!({"accountId":"two","projectId":"p"}),
    )
    .unwrap();
    grant.account_id = Some("one".into());
    assert_eq!(list(&grant, None, true), expected[3..]);
    assert!(list(&grant, Some("p"), true).is_empty());
    grant.project_id = Some("p".into());
    assert_eq!(list(&grant, None, true), expected[..3]);
    assert!(list(&grant, Some("other"), true).is_empty());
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
        ENTRY,
        "i",
        &json!({"threadId":"t","turnId":"v","attachments":[meta]}),
    )
    .unwrap();
    db.put(
        THREAD,
        "t",
        &json!({"threadId":"t","accountId":"first","projectId":"p"}),
    )
    .unwrap();
    assert!(!db.account_references_attachment("first", &meta).unwrap());
    db.put(TURN, "v", &json!({"threadId":"other"})).unwrap();
    assert!(!db.account_references_attachment("first", &meta).unwrap());
    db.put(TURN, "v", &json!({"threadId":"t"})).unwrap();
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
            TURN,
            id,
            &json!({
                "threadId":"t","turnId":id,"ownerId":db.id(),"number":number,"status":status,
                "access":access,"startedAt":1,"finishedAt":2,
            }),
        )
        .unwrap();
    }
    db.put(
        ENTRY,
        "m",
        &json!({
            "threadId":"t","turnId":"three","ownerId":db.id(),"entryId":"m",
            "kind":"message","position":1,"role":"assistant","text":"a\0é",
        }),
    )
    .unwrap();
    let page = db.page(&thread, None, 2).unwrap();
    assert_eq!(page.before, Some(2));
    assert_eq!(page.turns[0].turn_id, "two");
    assert_eq!(page.turns[0].access, Access::Edit);
    assert_eq!(page.entries[0].message().unwrap().text, "a\0é");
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
        assert!(db.task_run_page("t", 100, oversized).is_err());
    }
}

fn turn(owner_id: String, number: u64, status: Status) -> Turn {
    Turn {
        thread_id: "thread".into(),
        owner_id,
        turn_id: number.to_string(),
        number,
        started_at: 1,
        finished_at: Some(2),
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
        db.put(kinds::TURN, &entry.turn_id, &entry).unwrap();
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

#[test]
fn project_paths_require_live_projects_and_matching_grants() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("fixture"), "project fixture").unwrap();
    let binding = miso_protocol::Binding {
        path: "folder".into(),
        trusted: true,
    };
    db.save_binding("a", &binding, (1, 2)).unwrap();
    assert!(!db.registered_path("folder").unwrap());
    for id in ["a", "b"] {
        db.put(
            kinds::PROJECT,
            id,
            &miso_protocol::Project {
                project_id: id.into(),
                name: id.into(),
            },
        )
        .unwrap();
    }
    assert!(db.registered_path("folder").unwrap());
    let mut grant = Grant {
        client_id: "reader".into(),
        scopes: vec!["read".into()],
        project_id: None,
        account_id: None,
    };
    let all = db.project_views(&grant).unwrap();
    assert_eq!(all[0].project_id, "b");
    assert!(!all[0].trusted);
    assert_eq!(all[0].path, None);
    assert!(all[1].trusted);
    assert_eq!(all[1].path.as_deref(), Some("folder"));
    grant.account_id = Some("one".into());
    assert!(db.project_views(&grant).unwrap().is_empty());
    grant.project_id = Some("a".into());
    assert_eq!(db.project_views(&grant).unwrap().len(), 1);
    db.tombstone(kinds::PROJECT, "a").unwrap();
    assert!(!db.registered_path("folder").unwrap());
    assert!(db.project_views(&grant).unwrap().is_empty());
}
