//! Isolated encrypted stores, real signatures and the same record validation
//! used by the device service. No account, host path or network is required.

use super::{Authority, BTreeSet, Db, RULES, THREAD, apply, export_allowed};
use miso_protocol::{Grouping, Placement};
use miso_store::kinds;
use serde_json::{Value, json};

fn transfer(from: &Db, to: &Db, roster: &Authority<'_>) {
    let page = export_allowed(from, 0, roster, &RULES).unwrap();
    let tx = to.transaction().unwrap();
    apply(to, page, roster, &RULES).unwrap();
    tx.commit().unwrap();
}

fn layout(db: &Db) -> Value {
    json!(db.sidebar().unwrap())
}

fn chat(db: &Db, id: &str) {
    db.write(
        THREAD,
        id,
        &json!({
            "threadId":id,"projectId":null,"ownerId":db.id(),"title":"Test",
            "agent":"fake","location":{"kind":"local"},"access":"none",
            "turnId":"u","status":"completed","updatedAt":1
        }),
    )
    .unwrap();
}

fn place(db: &Db, id: &str, section: &str, before: Option<&str>) {
    db.place_thread(
        id,
        Placement::Section {
            section_id: section.into(),
            before_thread_id: before.map(str::to_owned),
        },
    )
    .unwrap();
}

#[test]
fn offline_move_rename_and_delete_converge_even_with_a_later_stale_name() {
    let root = tempfile::tempdir().unwrap();
    let a = Db::open(&root.path().join("a"), "temporary fixture a").unwrap();
    let b = Db::open(&root.path().join("b"), "temporary fixture b").unwrap();
    let founder = a.id();
    let roster = Authority {
        founder: &founder,
        active: BTreeSet::from([a.id(), b.id()]),
        removed: &BTreeSet::new(),
    };
    for id in ["one", "two", "three", "four"] {
        chat(&a, id);
    }
    a.create_section("x", "Work").unwrap();
    a.create_section("y", "Reviews").unwrap();
    a.create_section("z", "Remove me").unwrap();
    place(&a, "one", "z", None);
    transfer(&a, &b, &roster);

    a.delete_section("z").unwrap();
    a.rename_section("x", "Renamed").unwrap();
    a.group_threads(Grouping::Host).unwrap();
    place(&a, "two", "x", None);
    b.move_section("y", Some("x")).unwrap();
    place(&b, "three", "x", None);
    place(&b, "four", "z", None);
    b.rename_section("z", "Late change").unwrap();
    // Deliver the two pre-merge versions in opposite directions.
    let left = export_allowed(&a, 0, &roster, &RULES).unwrap();
    transfer(&b, &a, &roster);
    let tx = b.transaction().unwrap();
    apply(&b, left, &roster, &RULES).unwrap();
    tx.commit().unwrap();
    let expected = json!({
        "groupBy":"host","pinnedThreadIds":[],
        "sections":[
            {"sectionId":"y","name":"Reviews","threadIds":[]},
            {"sectionId":"x","name":"Renamed","threadIds":["three","two"]}
        ]
    });
    assert_eq!(layout(&a), expected);
    assert_eq!(layout(&b), expected);
    assert_eq!(b.list(kinds::THREAD).unwrap().len(), 4);
    assert!(b.rename_section("z", "Resurrect").is_err());
    // Inserting between equal positions may need to re-space existing
    // entries. It must not undo an offline move to another section.
    place(&a, "two", "y", None);
    place(&b, "one", "x", Some("two"));
    assert_eq!(
        layout(&b)["sections"][1]["threadIds"],
        json!(["three", "one", "two"])
    );
    transfer(&b, &a, &roster);
    transfer(&a, &b, &roster);
    assert_eq!(layout(&a), layout(&b));
    assert_eq!(layout(&a)["sections"][0]["threadIds"], json!(["two"]));
    assert_eq!(
        layout(&a)["sections"][1]["threadIds"],
        json!(["three", "one"])
    );
    drop(b);
    let b = Db::open(&root.path().join("b"), "temporary fixture b").unwrap();
    assert_eq!(layout(&a), layout(&b));
}

#[test]
fn reordering_writes_only_the_changed_position_and_repeating_a_pin_keeps_its_place() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "temporary fixture").unwrap();
    db.create_section("work", "Work").unwrap();
    for id in ["one", "two", "three"] {
        chat(&db, id);
        let before = db.revision().unwrap();
        place(&db, id, "work", None);
        assert_eq!(db.revision().unwrap() - before, 2);
    }
    let before = db.revision().unwrap();
    place(&db, "two", "work", Some("one"));
    assert_eq!(db.revision().unwrap() - before, 1);
    db.set_pinned("two", true).unwrap();
    db.set_pinned("one", true).unwrap();
    let before = db.revision().unwrap();
    db.set_pinned("two", true).unwrap();
    assert_eq!(db.revision().unwrap(), before);
    assert_eq!(layout(&db)["pinnedThreadIds"], json!(["two", "one"]));
}

#[test]
fn no_orphan_ids_and_repeated_insertions_keep_their_exact_order() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("profile"), "temporary fixture").unwrap();
    db.create_section("work", "Work").unwrap();
    place(&db, "a", "work", None);
    db.write(kinds::PIN, "b", &true).unwrap();
    let early = layout(&db);
    assert_eq!(early["pinnedThreadIds"], json!([]));
    assert_eq!(early["sections"][0]["threadIds"], json!([]));
    chat(&db, "a");
    chat(&db, "b");
    assert_eq!(layout(&db)["pinnedThreadIds"], json!(["b"]));
    place(&db, "b", "work", None);
    let mut expected = vec!["a".to_string()];
    for n in 0..80 {
        let id = format!("t{n}");
        chat(&db, &id);
        place(&db, &id, "work", Some("b"));
        expected.push(id);
    }
    expected.push("b".into());
    assert_eq!(layout(&db)["sections"][0]["threadIds"], json!(expected));
}

#[test]
fn invalid_signed_layout_values_reject_the_whole_page() {
    let root = tempfile::tempdir().unwrap();
    let a = Db::open(&root.path().join("a"), "temporary fixture a").unwrap();
    let b = Db::open(&root.path().join("b"), "temporary fixture b").unwrap();
    let founder = a.id();
    let roster = Authority {
        founder: &founder,
        active: BTreeSet::from([a.id(), b.id()]),
        removed: &BTreeSet::new(),
    };
    let fixture = kinds::Shared::<Value>::new;
    for (kind, id, value) in [
        (fixture(kinds::wire::TITLE), "thread", json!("bad\nlabel")),
        (fixture(kinds::wire::SECTION), "s", json!(" ")),
        (fixture(kinds::wire::SECTION), "s", json!("x".repeat(121))),
        (fixture(kinds::wire::SECTION_ORDER), "s", json!(1.5)),
        (fixture(kinds::wire::MEMBER_ORDER), "t", json!("zero")),
        (fixture(kinds::wire::SECTION_MEMBER), "t", json!("")),
        (
            fixture(kinds::wire::SECTION_MEMBER),
            "t",
            json!({"sectionId":"","position":0}),
        ),
        (fixture(kinds::wire::SECTION_MEMBER), "t", json!(["s", 1])),
        (
            fixture(kinds::wire::SECTION_MEMBER),
            "t",
            json!({"sectionId":"s","position":0,"ownerId":"other"}),
        ),
        (fixture(kinds::wire::PIN_ORDER), "t", json!(true)),
        (fixture(kinds::wire::GROUPING), "sidebar", json!("agent")),
        (
            fixture(kinds::wire::GROUPING),
            "sidebar",
            json!({"host":null}),
        ),
        (fixture(kinds::wire::GROUPING), "unknown", json!("project")),
    ] {
        let cursor = a.revision().unwrap();
        a.write(kinds::PIN, "first", &true).unwrap();
        let name = kind.name();
        a.write(kind, id, &value).unwrap();
        let page = export_allowed(&a, cursor, &roster, &RULES).unwrap();
        let tx = b.transaction().unwrap();
        assert_eq!(
            apply(&b, page, &roster, &RULES).unwrap_err().code,
            "invalid_params",
            "{name}"
        );
        assert_eq!(b.revision().unwrap(), 0);
        drop(tx);
    }
}
