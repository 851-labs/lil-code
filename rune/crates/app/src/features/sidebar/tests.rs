#![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

use super::{
    METHODS,
    order::{Block, Group, Row, arrange, beside, rows, step},
};
use crate::{App, Route, Section, testing::Ui};
use lil_rune_core::{
    connect_direct, fresh_id,
    model::{self, Thread},
    protocol::{Grouping, ProjectView, Sidebar},
    testing::{LossyProxy, Managed, Server},
};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};
use zeroize::Zeroizing;

// Arranging and looking

/// Start a conversation as the owner, outside the app, and wait until its
/// turn reaches `status`.
fn start(ui: &Ui, prompt: &str, title: &str, project: Option<&str>, status: &str) -> String {
    let receipt = ui.call(
        "thread.start",
        json!({"requestId": fresh_id(), "agent": "fake", "prompt": prompt, "projectId": project}),
    );
    let id = receipt["threadId"].as_str().unwrap().to_owned();
    for _ in 0..1000 {
        if server_row(ui, &id)["status"] == status {
            update(ui, &id, json!({"title": title}));
            return id;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{title} never became {status}");
}

fn done(ui: &Ui, title: &str) -> String {
    start(ui, "hi", title, None, "completed")
}

fn server_row(ui: &Ui, id: &str) -> Value {
    let list = ui.call("thread.list", json!({"includeArchived": true}));
    let rows = list["threads"].as_array().unwrap();
    rows.iter().find(|t| t["threadId"] == id).cloned().unwrap()
}

fn update(ui: &Ui, id: &str, mut change: Value) {
    change["requestId"] = json!(fresh_id());
    change["threadId"] = json!(id);
    ui.call("thread.update", change);
}

fn make_section(ui: &Ui, name: &str) -> String {
    let input = json!({"requestId": fresh_id(), "name": name});
    let made = ui.call("section.create", input);
    made["sectionId"].as_str().unwrap().to_owned()
}

fn put_in(ui: &Ui, id: &str, section: &str) {
    let placement = json!({"kind": "section", "sectionId": section});
    update(ui, id, json!({"placement": placement}));
}

fn sidebar(ui: &Ui) -> Value {
    ui.call("sidebar.read", json!({}))
}

/// The headings and titles in the list, top to bottom, as a screen reader
/// finds them.
fn shown(ui: &mut Ui) -> Vec<String> {
    fn list(node: &Value) -> Option<&Value> {
        if node["key"] == "sidebar-list" {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(list)
    }
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    let Some(rows) = list(&tree).and_then(|list| list["children"].as_array().cloned()) else {
        return vec![];
    };
    let mut rows: Vec<(f64, String)> = rows
        .iter()
        .filter_map(|row| {
            let name = row["name"].as_str()?;
            // A row is called “Title, status · project”.
            let name = match row["role"].as_str() {
                Some("button" | "heading") => format!("# {name}"),
                _ => name.split(", ").next().unwrap_or(name).to_owned(),
            };
            Some((row["bounds"][1].as_f64()?, name))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

#[track_caller]
fn until_rows(ui: &mut Ui, expected: &[&str]) {
    let begun = std::time::Instant::now();
    loop {
        ui.settle();
        let now = shown(ui);
        if now == expected {
            return;
        }
        if begun.elapsed() > Duration::from_secs(10) {
            println!("{}", ui.tree());
            panic!("the list shows {now:#?}\nnot {expected:#?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Let rows finish sliding to a new place, as a person would before aiming.
fn still(ui: &mut Ui) {
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
}

/// Open a row's menu with a secondary press on it.
#[track_caller]
fn menu(ui: &mut Ui, key: &str) {
    still(ui);
    let (x, y) = ui.rt().find(key).unwrap_or_else(|| panic!("no row {key}"));
    ui.rt().pointer_move(x, y);
    ui.rt().secondary_down(x, y);
    ui.rt().secondary_up(x, y);
    ui.settle();
}

#[track_caller]
fn pick(ui: &mut Ui, role: &str, item: &str) {
    ui.press(role, item);
}

fn key(ui: &mut Ui, key: Key) {
    ui.rt().key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    ui.settle();
}

fn focused(ui: &mut Ui, row: &str) -> bool {
    ui.rt()
        .find_by_role("listitem", row)
        .is_ok_and(|row| row.focused)
}

/// Replace what's in the open name editor and press Return.
#[track_caller]
fn name(ui: &mut Ui, field: &str, words: &str) {
    ui.until_shown("textbox", field);
    ui.settle();
    ui.rt().paste(words);
    ui.settle();
    key(ui, Key::Enter);
}

/// Drag one row onto another, a little above or below its middle.
#[track_caller]
fn drag(ui: &mut Ui, from: &str, to: &str, below: bool) {
    still(ui);
    let (x, y) = ui.rt().find(from).unwrap();
    let (tx, ty) = ui.rt().find(to).unwrap();
    let ty = ty + if below { 10.0 } else { -10.0 };
    ui.rt().pointer_move(x, y);
    ui.rt().pointer_down(x, y);
    for step in 1..=8 {
        let part = step as f32 / 8.0;
        ui.rt()
            .pointer_move(x + (tx - x) * part, y + (ty - y) * part);
        ui.rt().frame(1.0 / 60.0);
    }
    ui.settle();
    ui.snap("sidebar-drag");
    ui.rt().pointer_up(tx, ty);
    ui.settle();
}

// Order, as a pure function

fn thread(id: &str) -> Thread {
    model::read(&json!({
        "threadId": id, "projectId": null, "ownerId": "here", "title": id, "agent": "fake",
        "accountId": null, "model": null, "location": {"kind": "local"}, "baseCommit": null,
        "access": "none", "turnId": "t", "status": "completed", "updatedAt": 1, "path": null
    }))
    .unwrap()
}

fn organized(pins: &[&str], sections: &[(&str, &[&str])], group_by: Grouping) -> Sidebar {
    let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
    Sidebar {
        group_by,
        pinned_thread_ids: ids(pins),
        sections: sections
            .iter()
            .map(|(name, members)| lil_rune_core::protocol::Section {
                section_id: (*name).to_owned(),
                name: format!("Section {name}"),
                thread_ids: ids(members),
            })
            .collect(),
    }
}

/// “Title: a b” for each block.
fn plan(threads: &[Thread], blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| {
            let ids = block.threads.iter().map(|i| threads[*i].title.as_str());
            let ids = ids.collect::<Vec<_>>().join(" ");
            format!("{}: {ids}", block.title).trim_end().to_owned()
        })
        .collect()
}

#[test]
fn the_documented_order() {
    let mut threads: Vec<Thread> = ["a", "b", "c", "d", "e", "f"].map(thread).into();
    threads[5].archived = true;
    let sidebar = organized(
        &["c", "a"],
        &[("two", &["e"]), ("one", &[])],
        Grouping::None,
    );
    let blocks = arrange(&threads, &[], Some(&sidebar), "here");
    assert_eq!(
        plan(&threads, &blocks),
        [
            "Pinned: c a",
            "Section two: e",
            "Section one:",
            "Conversations: b d",
            "Archived: f"
        ]
    );
}

#[test]
fn a_conversation_appears_once_and_none_is_lost_when_the_reads_disagree() {
    let mut threads: Vec<Thread> = ["a", "b", "c", "d", "a", "e"].map(thread).into();
    // Archived since the sidebar was read, pinned since, and repeated.
    threads[1].archived = true;
    threads[3].pinned = true;
    let sidebar = organized(
        &["a", "b", "gone"],
        &[("one", &["a", "b", "c", "c", "gone"]), ("two", &["c"])],
        Grouping::None,
    );
    let blocks = arrange(&threads, &[], Some(&sidebar), "here");
    assert_eq!(
        plan(&threads, &blocks),
        [
            "Pinned: a d",
            "Section one: c",
            "Section two:",
            "Conversations: e",
            "Archived: b"
        ]
    );
}

#[test]
fn the_rest_groups_by_project_or_computer() {
    let mut threads: Vec<Thread> = ["a", "b", "c", "d", "e"].map(thread).into();
    threads[0].project_id = Some("p".into());
    threads[2].project_id = Some("p".into());
    threads[3].project_id = Some("missing".into());
    threads[1].owner_id = "abcdef-1".into();
    threads[4].owner_id = "abcdef-2".into();
    let projects = [ProjectView {
        project_id: "p".into(),
        name: "api".into(),
        path: None,
        trusted: false,
    }];
    let by = |group| {
        let sidebar = organized(&[], &[], group);
        plan(
            &threads,
            &arrange(&threads, &projects, Some(&sidebar), "here"),
        )
    };
    assert_eq!(
        by(Grouping::Project),
        ["api: a c", "No project: b e", "Unknown project: d"]
    );
    // Short IDs are long enough to tell two computers apart.
    assert_eq!(
        by(Grouping::Host),
        [
            "This computer: a c d",
            "Device abcdef-1: b",
            "Device abcdef-2: e"
        ]
    );
}

#[test]
fn a_filtered_reader_still_gets_every_row_in_order() {
    let mut threads: Vec<Thread> = ["a", "b", "c"].map(thread).into();
    threads[0].archived = true;
    threads[2].pinned = true;
    let blocks = arrange(&threads, &[], None, "here");
    assert_eq!(
        plan(&threads, &blocks),
        ["Pinned: c", "Conversations: b", "Archived: a"]
    );
}

#[test]
fn search_finds_titles_and_projects_even_in_closed_groups() {
    let mut threads: Vec<Thread> = ["Login fix", "Notes", "Old login"].map(thread).into();
    threads[1].project_id = Some("p".into());
    threads[2].archived = true;
    let projects = [ProjectView {
        project_id: "p".into(),
        name: "Payments API".into(),
        path: None,
        trusted: true,
    }];
    let blocks = arrange(&threads, &projects, None, "here");
    let find = |words: &str| -> Vec<String> {
        rows(&blocks, &threads, &projects, "here", &HashSet::new(), words)
            .iter()
            .map(|row| row.key().to_owned())
            .collect()
    };
    assert_eq!(find(""), ["Login fix", "Notes", "group-archived"]);
    assert_eq!(find("LOGIN"), ["Login fix", "group-archived", "Old login"]);
    assert_eq!(find("api pay"), ["Notes"]);
    assert!(find("nothing").is_empty());
}

#[test]
fn steps_and_drops_name_the_next_neighbor() {
    let order = ["a", "b", "c"].map(str::to_owned);
    assert_eq!(step(&order, "a", true), None);
    assert_eq!(step(&order, "b", true), Some(Some("a".into())));
    assert_eq!(step(&order, "a", false), Some(Some("c".into())));
    assert_eq!(step(&order, "b", false), Some(None));
    assert_eq!(step(&order, "c", false), None);
    assert_eq!(beside(&order, "x", "b", false), Some("b".into()));
    assert_eq!(beside(&order, "x", "c", true), None);
    // Never placed before itself.
    assert_eq!(beside(&order, "b", "a", true), Some("c".into()));
}

// Through the window

#[test]
fn changes_made_elsewhere_arrive_by_themselves() {
    let mut ui = Ui::start();
    ui.until_shown("button", "New conversation");
    ui.until("the lists", |app| app.features.sidebar.loads.ready);
    assert!(ui.tree().contains("No conversations yet"));
    ui.audit();

    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    let b = done(&ui, "Beta");
    let c = done(&ui, "Gamma");
    until_rows(&mut ui, &["Gamma", "Beta", "Alpha"]);

    let section = make_section(&ui, "Release");
    make_section(&ui, "Someday");
    put_in(&ui, &b, &section);
    update(&ui, &a, json!({"pinned": true}));
    update(&ui, &c, json!({"archived": true}));
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Alpha",
            "# Release",
            "Beta",
            "# Someday",
            "# Archived",
        ],
    );
    update(&ui, &a, json!({"title": "Alpha two"}));
    ui.press("button", "Archived");
    ui.press("button", "Release");
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Alpha two",
            "# Release",
            "# Someday",
            "# Archived",
            "Gamma",
        ],
    );
    let project = ui.project("api");
    ui.until("the project", move |app| app.project(&project).is_some());
    for method in ["thread.list", "sidebar.read", "project.list"] {
        assert!(ui.sent(method), "{method}");
    }
}

#[test]
fn rows_say_what_is_happening() {
    let mut ui = Ui::start();
    let project = ui.project("api");
    start(&ui, "wait", "Busy", Some(&project), "running");
    start(&ui, "question", "Asking", None, "waiting");
    start(&ui, "crash", "Broken", None, "failed");
    start(&ui, "hi", "Finished", Some(&project), "completed");
    ui.until_shown("listitem", "Busy, Running · api");
    ui.until_shown("listitem", "Asking, Waiting for you");
    ui.until_shown("listitem", "Broken, Failed");
    ui.until_shown("listitem", "Finished, api");
    assert!(ui.tree().contains("Updated just now"));

    // A status from a newer server is neither busy nor finished.
    ui.act(|app| {
        app.shared.threads[0].status = model::Open::Unknown("hibernating".into());
        super::arrange(app);
    });
    assert!(ui.tree().contains("Unknown (hibernating)"));
    ui.audit();
}

#[test]
fn one_unreadable_conversation_does_not_hide_the_rest() {
    let mut ui = Ui::start();
    let id = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    // The real row beside one from a server that changed its shape.
    let reply = json!({"threads": [{"threadId": "new", "title": 7}, server_row(&ui, &id)]});
    ui.act(move |app| {
        super::load::show(app, model::read(&reply).unwrap());
        super::arrange(app);
    });
    assert_eq!(shown(&mut ui), ["Alpha"]);
    assert!(
        ui.tree()
            .contains("1 conversation can’t be shown by this build.")
    );
}

#[test]
fn keys_move_through_rows_and_open_them() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.rt().focus_by_role("textbox", "Search conversations");
    key(&mut ui, Key::Down);
    assert!(focused(&mut ui, "Beta, Done"));
    key(&mut ui, Key::Down);
    assert!(focused(&mut ui, "Alpha, Done"));
    // Moving isn't opening.
    assert_eq!(ui.app().route, Route::New);
    key(&mut ui, Key::Enter);
    assert_eq!(ui.app().thread_id(), Some(a.as_str()));
    key(&mut ui, Key::Up);
    assert!(focused(&mut ui, "Beta, Done"));

    key(&mut ui, Key::Function(2));
    name(&mut ui, "Conversation name", "Beta two");
    until_rows(&mut ui, &["Beta two", "Alpha"]);
    assert!(focused(&mut ui, "Beta two, Done"));

    // The menu key opens the row's menu, and Escape returns to the row.
    key(&mut ui, Key::ContextMenu);
    ui.until_shown("menuitem", "Archive");
    key(&mut ui, Key::Escape);
    still(&mut ui);
    assert!(focused(&mut ui, "Beta two, Done"));
    ui.rt().focus_by_role("button", "Organize conversations");
    key(&mut ui, Key::Text(" ".into()));
    ui.until_shown("menuitemradio", "Project");
    key(&mut ui, Key::Escape);
    still(&mut ui);

    ui.press("button", "Settings");
    assert_eq!(ui.app().route, Route::Settings(Section::General));
    ui.press("button", "New conversation");
    assert_eq!(ui.app().route, Route::New);
}

#[test]
fn search_narrows_the_list_and_clears() {
    let mut ui = Ui::start();
    let project = ui.project("payments");
    start(&ui, "hi", "Alpha", Some(&project), "completed");
    let old = done(&ui, "Beta");
    update(&ui, &old, json!({"archived": true}));
    until_rows(&mut ui, &["Alpha", "# Archived"]);
    ui.fill("Search conversations", "paym");
    until_rows(&mut ui, &["Alpha"]);
    ui.press("button", "Clear search");
    until_rows(&mut ui, &["Alpha", "# Archived"]);
    ui.fill("Search conversations", "beta");
    until_rows(&mut ui, &["# Archived", "Beta"]);
    ui.audit();
    key(&mut ui, Key::Enter);
    assert_eq!(ui.app().thread_id(), Some(old.as_str()));
    key(&mut ui, Key::Escape);
    ui.fill("Search conversations", "zebra");
    assert!(ui.tree().contains("No matches"));
}

#[test]
fn the_row_menu_renames_pins_and_archives() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    let b = done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);

    menu(&mut ui, &a);
    ui.snap("sidebar-menu");
    ui.audit();
    pick(&mut ui, "menuitem", "Rename");
    ui.snap("sidebar-rename");
    name(&mut ui, "Conversation name", "Alpha two");
    until_rows(&mut ui, &["Beta", "Alpha two"]);
    assert_eq!(server_row(&ui, &a)["title"], "Alpha two");
    assert!(ui.sent("thread.update"));

    // A name the server wouldn't take stays in the field with the reason.
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Rename");
    name(&mut ui, "Conversation name", &"x".repeat(201));
    assert!(ui.tree().contains("That name is too long."));
    assert_eq!(ui.app().features.sidebar.draft.text.len(), 201);
    key(&mut ui, Key::Escape);
    assert!(ui.app().features.sidebar.edit.is_none());

    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Pin");
    ui.hears("Pinned “Alpha two”");
    until_rows(
        &mut ui,
        &["# Pinned", "Alpha two", "# Conversations", "Beta"],
    );
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Unpin");
    ui.hears("Unpinned “Alpha two”");
    until_rows(&mut ui, &["Beta", "Alpha two"]);

    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Archive");
    until_rows(&mut ui, &["Alpha two", "# Archived"]);
    ui.press("button", "Archived");
    until_rows(&mut ui, &["Alpha two", "# Archived", "Beta"]);
    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Restore");
    until_rows(&mut ui, &["Beta", "Alpha two"]);
}

#[test]
fn archiving_unfinished_work_asks_first() {
    let mut ui = Ui::start();
    let a = start(&ui, "wait", "Busy", None, "running");
    until_rows(&mut ui, &["Busy"]);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Archive");
    assert!(ui.tree().contains("It’s still working."));
    ui.press("button", "Cancel");
    assert_eq!(server_row(&ui, &a)["archived"], false);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Archive");
    ui.press("button", "Archive");
    until_rows(&mut ui, &["# Archived"]);
    assert_eq!(server_row(&ui, &a)["status"], "running");
}

#[test]
fn sections_are_made_renamed_moved_and_deleted() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    let b = done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);

    ui.press("button", "Organize conversations");
    ui.snap("sidebar-organize");
    ui.audit();
    pick(&mut ui, "menuitem", "New section…");
    name(&mut ui, "New section name", "One");
    until_rows(&mut ui, &["# One", "# Conversations", "Beta", "Alpha"]);

    // A new section can take the conversation it was made for.
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Move to section");
    ui.snap("sidebar-submenu");
    pick(&mut ui, "menuitem", "New section…");
    name(&mut ui, "New section name", "Two");
    until_rows(
        &mut ui,
        &["# One", "# Two", "Alpha", "# Conversations", "Beta"],
    );

    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Move to section");
    pick(&mut ui, "menuitemradio", "Two");
    until_rows(&mut ui, &["# One", "# Two", "Alpha", "Beta"]);
    // Choosing where it already is only closes the menu.
    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Move to section");
    pick(&mut ui, "menuitemradio", "Two");
    until_rows(&mut ui, &["# One", "# Two", "Alpha", "Beta"]);
    menu(&mut ui, &b);
    ui.said();
    pick(&mut ui, "menuitem", "Move up");
    ui.hears("Moved “Beta”");
    until_rows(&mut ui, &["# One", "# Two", "Beta", "Alpha"]);
    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Move down");
    until_rows(&mut ui, &["# One", "# Two", "Alpha", "Beta"]);
    menu(&mut ui, &b);
    pick(&mut ui, "menuitem", "Move to section");
    pick(&mut ui, "menuitemradio", "No section");
    until_rows(
        &mut ui,
        &["# One", "# Two", "Alpha", "# Conversations", "Beta"],
    );

    let two = sidebar(&ui)["sections"][1]["sectionId"].clone();
    let two = format!("group-section-{}", two.as_str().unwrap());
    menu(&mut ui, &two);
    ui.audit();
    pick(&mut ui, "menuitem", "Rename section");
    name(&mut ui, "Section name", "Second");
    until_rows(
        &mut ui,
        &["# One", "# Second", "Alpha", "# Conversations", "Beta"],
    );
    menu(&mut ui, &two);
    pick(&mut ui, "menuitem", "Move up");
    ui.hears("Moved section “Second”");
    until_rows(
        &mut ui,
        &["# Second", "Alpha", "# One", "# Conversations", "Beta"],
    );

    menu(&mut ui, &two);
    pick(&mut ui, "menuitem", "Delete section…");
    assert!(ui.tree().contains("Its conversations stay."));
    ui.snap("sidebar-delete-section");
    ui.press("button", "Cancel");
    assert_eq!(sidebar(&ui)["sections"].as_array().unwrap().len(), 2);
    menu(&mut ui, &two);
    pick(&mut ui, "menuitem", "Delete section…");
    ui.press("button", "Delete section");
    until_rows(&mut ui, &["# One", "# Conversations", "Beta", "Alpha"]);
    for method in [
        "section.create",
        "section.rename",
        "section.move",
        "section.delete",
    ] {
        assert!(ui.sent(method), "{method}");
    }
}

#[test]
fn grouping_is_shared_with_other_apps() {
    let mut ui = Ui::start();
    let project = ui.project("api");
    start(&ui, "hi", "Alpha", Some(&project), "completed");
    done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.press("button", "Organize conversations");
    pick(&mut ui, "menuitemradio", "Project");
    until_rows(&mut ui, &["# No project", "Beta", "# api", "Alpha"]);
    assert_eq!(sidebar(&ui)["groupBy"], "project");
    assert!(ui.sent("sidebar.group"));
    ui.press("button", "Organize conversations");
    pick(&mut ui, "menuitemradio", "Computer");
    until_rows(&mut ui, &["# This computer", "Beta", "Alpha"]);
    ui.call(
        "sidebar.group",
        json!({"requestId": fresh_id(), "groupBy": "none"}),
    );
    until_rows(&mut ui, &["Beta", "Alpha"]);
}

#[test]
fn dragging_reorders_pins_members_and_sections() {
    let mut ui = Ui::start();
    let (a, b, c) = (done(&ui, "Alpha"), done(&ui, "Beta"), done(&ui, "Gamma"));
    let (one, two) = (make_section(&ui, "One"), make_section(&ui, "Two"));
    update(&ui, &a, json!({"placement": {"kind": "pinned"}}));
    update(&ui, &b, json!({"placement": {"kind": "pinned"}}));
    let heading = |id: &str| format!("group-section-{id}");
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Alpha",
            "Beta",
            "# One",
            "# Two",
            "# Conversations",
            "Gamma",
        ],
    );
    drag(&mut ui, &b, &a, false);
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Beta",
            "Alpha",
            "# One",
            "# Two",
            "# Conversations",
            "Gamma",
        ],
    );
    // Into an empty section, by its heading.
    drag(&mut ui, &c, &heading(&one), true);
    until_rows(
        &mut ui,
        &["# Pinned", "Beta", "Alpha", "# One", "Gamma", "# Two"],
    );
    // Out of the pins, below a member.
    drag(&mut ui, &a, &c, true);
    until_rows(
        &mut ui,
        &["# Pinned", "Beta", "# One", "Gamma", "Alpha", "# Two"],
    );
    drag(&mut ui, &heading(&two), &heading(&one), false);
    until_rows(
        &mut ui,
        &["# Pinned", "Beta", "# Two", "# One", "Gamma", "Alpha"],
    );
    assert!(ui.sent("section.move"));
    assert!(ui.app().features.sidebar.mark.is_none());
}

#[test]
fn a_stale_move_says_so_and_shows_the_current_order() {
    let mut ui = Ui::start();
    let (a, b) = (done(&ui, "Alpha"), done(&ui, "Beta"));
    update(&ui, &a, json!({"placement": {"kind": "pinned"}}));
    until_rows(&mut ui, &["# Pinned", "Alpha", "# Conversations", "Beta"]);
    // It was unpinned elsewhere, and this window hasn't heard yet.
    update(&ui, &a, json!({"pinned": false}));
    ui.act(move |app| {
        let placement = lil_rune_core::protocol::Placement::Pinned {
            before_thread_id: Some(a),
        };
        super::actions::place(app, &b, placement);
    });
    ui.until("the refusal", |app| app.features.sidebar.problem.is_some());
    assert!(ui.tree().contains("Something changed"));
    ui.audit();
    ui.snap("sidebar-problem");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.press("button", "Dismiss");
    assert!(ui.app().features.sidebar.problem.is_none());
}

#[test]
fn a_lost_reply_keeps_the_name_and_waits_for_a_check() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Rename");
    proxy.lose_replies(true);
    name(&mut ui, "Conversation name", "Alpha two");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    assert_eq!(ui.app().features.sidebar.draft.text, "Alpha two");
    assert!(ui.tree().contains("Not confirmed"));
    proxy.lose_replies(false);
}

#[test]
fn a_filtered_reader_gets_a_plain_list_without_organizing() {
    let server = Server::start();
    let setup = Ui::with(server, |server| Box::pin(server.owner()));
    let (api, other) = (setup.project("api"), setup.project("other"));
    let a = start(&setup, "hi", "Alpha", Some(&api), "completed");
    start(&setup, "hi", "Hidden", Some(&other), "completed");
    let b = start(&setup, "hi", "Beta", Some(&api), "completed");
    update(&setup, &a, json!({"pinned": true}));
    make_section(&setup, "Private");

    let mut ui = setup;
    let project = api.clone();
    let narrow = ui
        .tokio
        .block_on(ui.server.scoped(&["read", "organize"], Some(&project)))
        .unwrap();
    ui.act(move |app| app.connected(narrow));
    until_rows(&mut ui, &["# Pinned", "Alpha", "# Conversations", "Beta"]);
    assert!(ui.app().shared.sidebar.is_none());
    assert!(!ui.shows("button", "Organize conversations"));
    assert!(!ui.tree().contains("Private"));
    // It never asked for what it can't have.
    assert!(
        !ui.app()
            .api
            .as_ref()
            .unwrap()
            .log()
            .iter()
            .any(|call| call.method == "sidebar.read")
    );
    ui.snap("sidebar-filtered");
    ui.audit();

    // Names, pins and archiving still work, order and sections don't.
    menu(&mut ui, &b);
    assert!(!ui.shows("menuitem", "Move to section"));
    pick(&mut ui, "menuitem", "Pin");
    ui.until("the pin", |app| app.shared.threads.iter().all(|t| t.pinned));

    let reader = ui
        .tokio
        .block_on(ui.server.scoped(&["read"], Some(&project)))
        .unwrap();
    ui.act(move |app| app.connected(reader));
    ui.until("the list", |app| app.shared.threads.len() == 2);
    menu(&mut ui, &b);
    assert!(ui.app().features.sidebar.menu.is_none());
    ui.act(|app: &mut App| app.go(Route::Settings(Section::Projects)));
    ui.until_shown("listitem", "api");
    assert!(!ui.shows("button", "Add project") && !ui.shows("button", "Rename api"));
    assert!(ui.tree().contains("can’t add or change them"));
    ui.audit();
}

#[test]
fn thousands_of_rows_draw_only_what_is_visible() {
    let mut ui = Ui::start();
    ui.until("the lists", |app| app.features.sidebar.loads.ready);
    ui.act(|app| {
        app.shared.threads = (0..5000).map(|n| thread(&format!("Row {n}"))).collect();
        super::arrange(app);
    });
    let drawn = shown(&mut ui).len();
    assert!(drawn > 5 && drawn < 60, "{drawn} rows drawn");
    let begun = std::time::Instant::now();
    for _ in 0..60 {
        ui.rt().wheel(130.0, 500.0, 400.0);
        ui.rt().frame(1.0 / 60.0);
    }
    let took = begun.elapsed();
    // Generous for an unoptimized build on a busy machine.
    assert!(took < Duration::from_secs(3), "60 frames took {took:?}");
    ui.act(|app| app.open_thread("Row 4000"));
    ui.settle();
    ui.until("the open row to scroll into view", |_| true);
    assert!(shown(&mut ui).contains(&"Row 4000".to_owned()));
}

// Projects

fn projects(ui: &mut Ui) {
    ui.until("the lists", |app| app.features.sidebar.loads.projects_ready);
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
}

#[test]
fn a_project_is_added_with_an_explicit_trust_choice() {
    let mut ui = Ui::start();
    let path = ui.server.repository("shop");
    projects(&mut ui);
    assert!(ui.tree().contains("No projects yet"));
    ui.audit();
    ui.press("button", "Add project");
    ui.fill("Folder path", "shop");
    // Nothing happens until the person decides about trust.
    assert!(ui.tree().contains("Decide whether you trust it first."));
    ui.refuse("button", "Add project");
    assert!(!ui.sent("project.register"));
    ui.press("radio", "Don’t trust it yet");
    ui.press("button", "Add project");
    assert!(ui.tree().contains("full path"));
    ui.audit();

    ui.press("button", "Choose folder…");
    assert!(ui.rt().file_dialog().is_some());
    ui.rt().resolve_file_dialog(Some(path.clone())).unwrap();
    ui.settle();
    // Trust was for the folder typed before, so the new one asks again.
    ui.refuse("button", "Add project");
    ui.press("radio", "Don’t trust it yet");
    ui.snap("sidebar-project-form");
    ui.press("button", "Add project");
    ui.until("the project", |app| app.shared.projects.len() == 1);
    assert!(ui.sent("project.register"));
    let project = ui.app().shared.projects[0].clone();
    assert_eq!((project.name.as_str(), project.trusted), ("shop", false));
    assert_eq!(project.path.as_deref(), path.to_str());

    // Adding the same folder again is refused, and the form keeps it.
    ui.press("button", "Add project");
    ui.fill("Folder path", path.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    ui.press("button", "Add project");
    ui.until("the refusal", |app| {
        app.features.sidebar.projects.form.failure.is_some()
    });
    ui.press("button", "Cancel");

    ui.press("button", "Rename shop");
    name(&mut ui, "Project name", "Shop front");
    ui.until("the name", |app| {
        app.shared.projects[0].name == "Shop front"
    });
    assert!(ui.sent("project.update"));
    ui.snap("sidebar-projects");
}

#[test]
fn trust_and_folder_change_after_a_warning() {
    let mut ui = Ui::start();
    ui.project("shop");
    let moved = ui.server.repository("moved");
    ui.until("the project", |app| app.shared.projects.len() == 1);
    projects(&mut ui);
    ui.press("button", "Stop trusting shop");
    assert!(ui.tree().contains("No files are deleted."));
    ui.press("button", "Cancel");
    assert!(!ui.sent("project.bind"));
    ui.press("button", "Stop trusting shop");
    ui.press("button", "Stop trusting");
    ui.until("the change", |app| !app.shared.projects[0].trusted);
    assert!(ui.sent("project.bind"));
    ui.press("button", "Trust shop");
    ui.press("button", "Trust folder");
    ui.until("the trust", |app| app.shared.projects[0].trusted);

    ui.press("button", "Change folder shop");
    ui.fill("Folder path", moved.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    ui.snap("sidebar-project-move");
    ui.audit();
    ui.press("button", "Use this folder");
    let path = moved.to_str().unwrap().to_owned();
    ui.until("the folder", move |app| {
        app.shared.projects[0].path.as_deref() == Some(&path)
    });
}

#[test]
fn a_folder_cannot_move_while_work_runs_in_it() {
    let mut ui = Ui::start();
    let project = ui.project("shop");
    start(&ui, "wait", "Busy", Some(&project), "running");
    projects(&mut ui);
    ui.press("button", "Stop trusting shop");
    ui.press("button", "Stop trusting");
    ui.until("the refusal", |app| {
        app.features.sidebar.projects.problem.is_some()
    });
    assert!(ui.app().shared.projects[0].trusted);
    assert!(ui.tree().contains("still working. Let it finish"));
    ui.snap("sidebar-project-busy");
    ui.audit();
}

#[test]
fn a_failed_reload_keeps_the_list_and_offers_a_retry() {
    use crate::recovery::{Act, tapped};
    let (mut ui, tap) = tapped(Server::start());
    done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    tap.set("thread.list", Act::LoseReply);
    ui.act(super::load::reload);
    ui.until("the failure", |app| {
        app.features.sidebar.loads.failure.is_some()
    });
    assert!(ui.tree().contains("The list may be out of date."));
    assert_eq!(shown(&mut ui), ["Alpha"]);
    ui.press("button", "Try again");
    assert!(ui.app().features.sidebar.loads.ready);
}

#[test]
fn a_list_that_never_loaded_says_so_once() {
    let mut ui = Ui::start();
    // A reply still on its way would be taken for the next one's.
    ui.until("the first lists", |app| {
        let sidebar = &app.features.sidebar;
        sidebar.loads.projects_ready && !sidebar.settling
    });
    ui.settle();
    ui.server.stop();
    ui.act(|app| {
        app.features.sidebar = Default::default();
        super::load::reload(app);
    });
    ui.until("both failures", |app| {
        let loads = &app.features.sidebar.loads;
        loads.failure.is_some() && loads.sidebar_failure.is_some()
    });
    assert_eq!(ui.rt().find_all_by_role("button", "Try again").len(), 1);
    assert!(!ui.tree().contains("The list may be out of date."));
}

#[test]
fn a_full_column_looks_right() {
    let mut ui = Ui::start();
    let api = ui.project("api");
    let site = ui.project("marketing-site-with-a-rather-long-name");
    let a = start(&ui, "hi", "Fix the login redirect", Some(&api), "completed");
    let long = "A very long conversation title that has to be cut somewhere sensible";
    let b = start(&ui, "hi", long, Some(&site), "completed");
    let c = start(&ui, "crash", "Broken import", None, "failed");
    start(&ui, "question", "Which database?", Some(&api), "waiting");
    start(&ui, "wait", "Long refactor", Some(&api), "running");
    done(&ui, "Loose thoughts");
    let d = done(&ui, "Old idea");
    let section = make_section(&ui, "Release 2");
    make_section(&ui, "Someday");
    update(&ui, &a, json!({"pinned": true}));
    update(&ui, &d, json!({"archived": true}));
    put_in(&ui, &b, &section);
    put_in(&ui, &c, &section);
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Fix the login redirect",
            "# Release 2",
            long,
            "Broken import",
            "# Someday",
            "# Conversations",
            "Loose thoughts",
            "Long refactor",
            "Which database?",
            "# Archived",
        ],
    );
    ui.act(move |app| app.open_thread(a));
    let (x, y) = ui.rt().find(&b).unwrap();
    ui.rt().pointer_move(x, y);
    ui.snap("sidebar-column");
    ui.audit();
    let rows = &ui.app().features.sidebar.rows;
    let keys: HashSet<&str> = rows.iter().map(Row::key).collect();
    assert_eq!(keys.len(), rows.len());
    assert!(keys.contains(Group::Archived.key().as_str()));
    assert_eq!(METHODS.len(), 12);
}

#[test]
fn the_smallest_window_still_works() {
    let mut ui = Ui::start();
    let name = "a-project-with-a-name-that-goes-on-for-quite-a-while-and-then-some";
    let project = ui.project(name);
    let title = "A conversation title that also goes on for quite a while and then some";
    let id = start(&ui, "question", title, Some(&project), "waiting");
    until_rows(&mut ui, &[title]);
    ui.rt().set_viewport((760.0, 480.0), 2.0);
    // The pointer finds the row's button only while it's over the row.
    let (x, y) = ui.rt().find(&id).unwrap();
    ui.rt().pointer_move(x, y);
    ui.settle();
    ui.press("button", &format!("Actions for {title}"));
    ui.until_shown("menuitem", "Archive");
    ui.snap("sidebar-small");
    key(&mut ui, Key::Escape);
    projects(&mut ui);
    ui.press("button", &format!("Change folder {name}"));
    ui.snap("sidebar-small-projects");
    ui.audit();
    // Nothing in the page is wider than the window.
    let button = ui.rt().find_by_role("button", "Choose folder…").unwrap();
    assert!(
        button.rect[0] + button.rect[2] <= 760.0,
        "{:?}",
        button.rect
    );
}

// Words that must not be lost, and commands that must not run twice

/// A window whose replies can be lost on the way.
fn lossy() -> (Ui, LossyProxy, tokio::runtime::Runtime) {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    (ui, proxy, net)
}

/// How often the app itself sent a method, answered or not.
fn attempts(ui: &mut Ui, method: &str) -> usize {
    let api = ui.app().api.clone().unwrap();
    let log = api.log();
    log.iter().filter(|call| call.method == method).count()
}

/// Let a settled lost reply and the lists after it arrive.
#[track_caller]
fn until_settled(ui: &mut Ui) {
    ui.until("the outcome", |app| {
        app.unresolved.is_empty() && !app.features.sidebar.settling
    });
}

fn value(ui: &mut Ui, field: &str) -> String {
    ui.until_shown("textbox", field);
    fn find<'a>(node: &'a Value, field: &str) -> Option<&'a Value> {
        if node["role"] == "text-input" && node["name"] == field {
            return Some(node);
        }
        let mut children = node["children"].as_array()?.iter();
        children.find_map(|child| find(child, field))
    }
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    let node = find(&tree, field).unwrap_or_else(|| panic!("no {field}: {tree}"));
    node["value"].as_str().unwrap_or_default().to_owned()
}

fn reconnect(ui: &mut Ui) {
    let api = ui.tokio.block_on(ui.server.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the lists", |app| {
        app.features.sidebar.loads.projects_ready && !app.features.sidebar.settling
    });
}

#[test]
fn a_section_is_not_made_twice_after_a_lost_reply() {
    let (mut ui, proxy, _net) = lossy();
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    ui.press("button", "Organize conversations");
    pick(&mut ui, "menuitem", "New section…");
    proxy.lose_replies(true);
    name(&mut ui, "New section name", "Work");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);
    assert_eq!(attempts(&mut ui, "section.create"), 1);

    // Return, leaving the field and a fresh editor all wait for the card.
    key(&mut ui, Key::Enter);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Move to section");
    pick(&mut ui, "menuitem", "New section…");
    name(&mut ui, "New section name", "Work");
    ui.press("button", "New conversation");
    ui.settle();
    assert_eq!(attempts(&mut ui, "section.create"), 1);
    assert!(ui.tree().contains("settle the notice at the top"));
    assert_eq!(value(&mut ui, "New section name"), "Work");
    ui.audit();
    ui.snap("sidebar-section-unconfirmed");

    // The retry is the same request, and closes the editor that sent it.
    ui.press("button", "Retry same request");
    until_settled(&mut ui);
    assert_eq!(sidebar(&ui)["sections"].as_array().unwrap().len(), 1);
    let state = &ui.app().features.sidebar;
    assert!(state.parked.is_empty(), "the first editor is done");

    // The second was typed separately, so it can be used now.
    ui.rt().focus_by_role("textbox", "New section name");
    ui.settle();
    key(&mut ui, Key::Enter);
    ui.until("the second section", |app| {
        super::actions::sections(app).len() == 2
    });
    assert!(!ui.shows("textbox", "New section name"));
}

#[test]
fn a_project_is_not_added_twice_after_a_lost_reply() {
    let (mut ui, proxy, _net) = lossy();
    let path = ui.server.repository("shop");
    projects(&mut ui);
    ui.press("button", "Add project");
    ui.fill("Folder path", path.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    proxy.lose_replies(true);
    ui.press("button", "Add project");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    proxy.lose_replies(false);

    ui.refuse("button", "Add project");
    ui.rt().focus_by_role("textbox", "Folder path");
    ui.settle();
    key(&mut ui, Key::Enter);
    assert_eq!(attempts(&mut ui, "project.register"), 1);
    assert!(ui.tree().contains("settle the notice at the top"));
    assert_eq!(value(&mut ui, "Folder path"), path.to_str().unwrap());
    ui.audit();
    ui.snap("sidebar-project-unconfirmed");

    ui.press("button", "Retry same request");
    until_settled(&mut ui);
    assert_eq!(ui.app().shared.projects.len(), 1);
    assert!(!ui.shows("textbox", "Folder path"), "the form is done");
}

#[test]
fn a_create_that_never_happened_can_be_sent_again() {
    let mut ui = Ui::start();
    let path = ui.server.repository("shop");
    projects(&mut ui);
    ui.press("button", "Add project");
    ui.fill("Folder path", path.to_str().unwrap());
    ui.press("radio", "Don’t trust it yet");
    // The request is lost on the way there, which looks the same from here.
    ui.act(|app| {
        let input = lil_rune_core::protocol::Register {
            request_id: "lost".into(),
            path: "/nowhere".into(),
            name: None,
            trusted: false,
        };
        let method = lil_rune_core::protocol::methods::PROJECT_REGISTER;
        let api = app.api.clone().unwrap();
        let item = api.prepare(method, &input, None, "Add project").unwrap();
        app.unresolved.push(crate::app::Unresolved {
            item,
            failure: Some(lil_rune_core::Failure::Unconfirmed),
            retrying: false,
        });
    });
    ui.refuse("button", "Add project");
    assert_eq!(attempts(&mut ui, "project.register"), 0);
    ui.press("button", "I checked it");
    ui.press("button", "Add project");
    ui.until("the project", |app| app.shared.projects.len() == 1);
    assert_eq!(attempts(&mut ui, "project.register"), 1);
}

#[test]
fn typed_names_survive_lost_access_where_they_were_typed() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    done(&ui, "Beta");
    let issued = ui.call(
        "client.issue",
        json!({"requestId": fresh_id(), "scopes": ["read", "organize"]}),
    );
    let token = Zeroizing::new(issued["token"].as_str().unwrap().to_owned());
    let (url, dir) = (ui.server.url.clone(), ui.server.dir.path().to_owned());
    let api = ui
        .tokio
        .block_on(connect_direct(&url, token, None, Some(&dir)))
        .unwrap();
    ui.act(move |app| app.connected(api));
    until_rows(&mut ui, &["Beta", "Alpha"]);

    // An untouched editor isn't work. A typed name is.
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Rename");
    ui.until_shown("textbox", "Conversation name");
    assert!(crate::features::unsaved(ui.app()).is_none());
    ui.rt().paste("Alpha but better");
    ui.settle();
    let words = crate::features::unsaved(ui.app()).unwrap();
    assert!(words.contains("a conversation name"), "{words}");

    ui.call(
        "client.revoke",
        json!({"requestId": fresh_id(), "clientId": issued["clientId"]}),
    );
    ui.until("the removal", |app| app.revoked);
    // The server's own names are gone. Only the typed one is left.
    let state = &ui.app().features.sidebar;
    assert!(state.rows.is_empty() && state.edit.is_none());
    assert!(state.parked.iter().all(|(edit, _)| edit.failure.is_none()));
    assert!(crate::features::unsaved(ui.app()).is_some());

    reconnect(&mut ui);
    assert_eq!(value(&mut ui, "Conversation name"), "Alpha but better");
    let edit = ui.app().features.sidebar.edit.as_ref().unwrap();
    assert_eq!(edit.subject, super::actions::Subject::Thread(a.clone()));
    // Nothing was sent by itself.
    assert_eq!(attempts(&mut ui, "thread.update"), 0);
    assert_eq!(server_row(&ui, &a)["title"], "Alpha");
    ui.rt().focus_by_role("textbox", "Conversation name");
    ui.settle();
    key(&mut ui, Key::Enter);
    until_rows(&mut ui, &["Beta", "Alpha but better"]);

    // A new section's name stays too, and a second editor doesn't drop it.
    ui.press("button", "Organize conversations");
    pick(&mut ui, "menuitem", "New section…");
    ui.until_shown("textbox", "New section name");
    ui.rt().paste("Someday");
    ui.settle();
    ui.act(App::disconnect);
    reconnect(&mut ui);
    assert_eq!(value(&mut ui, "New section name"), "Someday");
    ui.snap("sidebar-kept-name");

    // Another server never sees it.
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the lists", |app| app.features.sidebar.loads.ready);
    assert!(!ui.tree().contains("Someday"));
    assert!(crate::features::unsaved(ui.app()).is_none());
    reconnect(&mut ui);
    assert!(!ui.shows("textbox", "New section name"));
}

#[test]
fn a_name_sent_as_access_ended_is_settled_after_reconnecting() {
    let (mut ui, proxy, _net) = lossy();
    ui.until("the lists", |app| app.features.sidebar.loads.ready);
    ui.press("button", "Organize conversations");
    pick(&mut ui, "menuitem", "New section…");
    proxy.lose_replies(true);
    name(&mut ui, "New section name", "Work");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    ui.act(App::disconnect);
    proxy.lose_replies(false);
    let (url, token) = (proxy.url.clone(), Zeroizing::new(ui.server.token.clone()));
    let dir = ui.server.dir.path().to_owned();
    let api = ui
        .tokio
        .block_on(connect_direct(&url, token, None, Some(&dir)))
        .unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the lists", |app| {
        app.features.sidebar.loads.ready && !app.features.sidebar.settling
    });
    assert_eq!(value(&mut ui, "New section name"), "Work");
    ui.rt().focus_by_role("textbox", "New section name");
    ui.settle();
    key(&mut ui, Key::Enter);
    assert_eq!(attempts(&mut ui, "section.create"), 0);
    ui.press("button", "Retry same request");
    until_settled(&mut ui);
    assert!(!ui.shows("textbox", "New section name"));
    assert_eq!(sidebar(&ui)["sections"].as_array().unwrap().len(), 1);
}

#[test]
fn folders_and_project_names_survive_lost_access() {
    let mut ui = Ui::start();
    ui.project("shop");
    ui.project("till");
    let moved = ui.server.repository("moved");
    ui.until("the projects", |app| app.shared.projects.len() == 2);
    projects(&mut ui);
    // One form, then another. Neither loses what's in it.
    ui.press("button", "Change folder shop");
    ui.fill("Folder path", moved.to_str().unwrap());
    ui.press("radio", "Don’t trust it yet");
    ui.press("button", "Add project");
    ui.fill("Folder path", "/a/new/place");
    ui.fill("Name", "Place");
    ui.press("button", "Rename till");
    ui.until_shown("textbox", "Project name");
    ui.rt().paste("Till two");
    ui.settle();
    let words = crate::features::unsaved(ui.app()).unwrap();
    assert!(words.contains("a project folder") && words.contains("a project name"));

    ui.act(App::disconnect);
    assert!(crate::features::unsaved(ui.app()).is_some());
    reconnect(&mut ui);
    projects(&mut ui);
    assert_eq!(value(&mut ui, "Folder path"), "/a/new/place");
    assert_eq!(value(&mut ui, "Name"), "Place");
    assert_eq!(value(&mut ui, "Project name"), "Till two");
    ui.snap("sidebar-kept-forms");
    ui.press("button", "Change folder shop");
    assert_eq!(value(&mut ui, "Folder path"), moved.to_str().unwrap());
    assert!(!ui.shows("textbox", "Name"));
    ui.press("button", "Use this folder");
    let path = moved.to_str().unwrap().to_owned();
    ui.until("the folder", move |app| {
        let mut projects = app.shared.projects.iter();
        projects.any(|p| p.name == "shop" && p.path.as_deref() == Some(&path) && !p.trusted)
    });
    ui.press("button", "Save name");
    ui.until("the name", |app| {
        app.shared.projects.iter().any(|p| p.name == "Till two")
    });
    // Only the new project is left, and canceling is a decision.
    ui.press("button", "Add project");
    assert_eq!(value(&mut ui, "Folder path"), "/a/new/place");
    ui.press("button", "Cancel");
    assert!(crate::features::unsaved(ui.app()).is_none());

    ui.press("button", "Rename Till two");
    ui.until_shown("textbox", "Project name");
    ui.rt().paste("Elsewhere");
    ui.settle();
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    assert!(crate::features::unsaved(ui.app()).is_none());
}

// Text other people chose

#[test]
fn hidden_characters_are_spelled_out_before_trusting() {
    let mut ui = Ui::start();
    let path = ui.server.repository("invoice\u{202E}gpj");
    let raw = path.to_str().unwrap().to_owned();
    ui.call(
        "project.register",
        json!({"requestId": fresh_id(), "path": raw, "name": "shop\u{202E}pohs", "trusted": false}),
    );
    ui.until("the project", |app| app.shared.projects.len() == 1);
    projects(&mut ui);
    let (name, folder) = ("shop\\u{202E}pohs", "invoice\\u{202E}gpj");
    let clean = |ui: &mut Ui| {
        let tree = ui.tree();
        !tree.contains('\u{202E}') && !tree.contains("\\u202e")
    };
    ui.until_shown("button", &format!("Trust {name}"));
    assert!(clean(&mut ui));
    ui.press("button", &format!("Trust {name}"));
    let ask = ui.app().confirm.as_ref().unwrap();
    assert_eq!(ask.title, format!("Trust “{name}”?"));
    assert!(ask.body.contains(folder), "{}", ask.body);
    assert!(clean(&mut ui));
    ui.snap("sidebar-trust-hidden");
    ui.press("button", "Trust folder");
    // The server got the real path.
    ui.until("the trust", |app| app.shared.projects[0].trusted);
    assert_eq!(ui.app().shared.projects[0].path.as_deref(), Some(&*raw));

    ui.press("button", &format!("Stop trusting {name}"));
    let ask = ui.app().confirm.as_ref().unwrap();
    assert_eq!(ask.title, format!("Stop trusting “{name}”?"));
    ui.press("button", "Cancel");
    ui.press("button", &format!("Change folder {name}"));
    ui.fill("Folder path", &raw);
    assert!(ui.tree().contains("This path has hidden characters"));
    ui.audit();
    ui.snap("sidebar-folder-hidden");
}

#[test]
fn titles_from_elsewhere_are_spelled_out_in_the_list() {
    let mut ui = Ui::start();
    let project = ui.project("shop");
    let a = start(&ui, "hi", "Alpha", Some(&project), "completed");
    until_rows(&mut ui, &["Alpha"]);
    // This server refuses such names, but another version may have kept some.
    ui.hold();
    let section = lil_rune_core::protocol::Section {
        section_id: "s".into(),
        name: "Work\u{200B}".into(),
        thread_ids: vec![],
    };
    ui.act(|app| {
        app.shared.threads[0].title = "Alpha\u{202E}ahpla".into();
        app.shared.projects[0].name = "shop\u{2066}".into();
        app.shared.sidebar.as_mut().unwrap().sections = vec![section];
        super::arrange(app);
    });
    let hidden = ['\u{202E}', '\u{200B}', '\u{2066}'];
    let tree = ui.tree();
    assert!(!tree.contains(hidden));
    let [title, project, section] = [
        "Alpha\\\\u{202E}ahpla",
        "shop\\\\u{2066}",
        "Work\\\\u{200B}",
    ];
    for words in [title, project, section] {
        assert!(tree.contains(words), "{words}\n{tree}");
    }
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Move to section");
    ui.until_shown("menuitemradio", "Work\\u{200B}");
    assert!(!ui.tree().contains(hidden));
    key(&mut ui, Key::Escape);
    key(&mut ui, Key::Escape);
    menu(&mut ui, "group-section-s");
    pick(&mut ui, "menuitem", "Delete section…");
    let ask = ui.app().confirm.as_ref().unwrap();
    assert_eq!(ask.title, "Delete section “Work\\u{200B}”?");
    assert!(!ui.tree().contains(hidden));
}

// The app's own server

/// Files keeps working after a project's trust or folder changes, on the
/// same connection. The server ends the project's old tokens each time.
#[test]
fn files_open_again_after_trust_or_the_folder_changes() {
    let managed = std::sync::Arc::new(Managed::new());
    let service = managed.clone();
    let mut ui = Ui::with(Server::start(), move |_| {
        Box::pin(async move { service.connect().await })
    });
    let api = ui.app().api.clone().unwrap();
    let shop = ui.server.repository("shop");
    let moved = ui.server.repository("moved");
    std::fs::write(moved.join("only here.txt"), "moved\n").unwrap();
    projects(&mut ui);
    ui.press("button", "Add project");
    ui.fill("Folder path", shop.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    ui.press("button", "Add project");
    ui.until("the project", |app| app.shared.projects.len() == 1);
    let project = ui.app().shared.projects[0].project_id.clone();
    let input = serde_json::from_value(json!({
        "requestId": fresh_id(), "projectId": project, "agent": "fake",
        "access": "none", "prompt": "hello",
    }))
    .unwrap();
    ui.act(move |app| {
        let method = lil_rune_core::protocol::methods::THREAD_START;
        app.send(method, input, None, "Start", |_, result| {
            result.unwrap();
        });
    });
    ui.until("the finished conversation", |app| {
        let mut threads = app.shared.threads.iter();
        threads.any(|t| t.status == model::Open::Known(lil_rune_core::protocol::Status::Completed))
    });
    let thread = ui.app().shared.threads[0].thread_id.clone();

    let files = |ui: &mut Ui, file: &str| {
        let thread = thread.clone();
        ui.act(move |app| {
            app.open_thread(thread);
            app.show_pane(crate::Pane::Files);
        });
        let begun = std::time::Instant::now();
        while !ui.shows("treeitem", file) {
            // The panel waits for the person after its token stopped working.
            if ui.shows("button", "Continue") {
                ui.press("button", "Continue");
            }
            assert!(begun.elapsed().as_secs() < 10, "{file}\n{}", ui.tree());
            std::thread::sleep(Duration::from_millis(10));
            ui.settle();
        }
    };
    files(&mut ui, "README.md");
    let trusted = |ui: &mut Ui, trusted: bool| {
        ui.until("the trust", move |app| {
            app.shared.projects[0].trusted == trusted
        });
    };

    projects(&mut ui);
    ui.press("button", "Stop trusting shop");
    ui.press("button", "Stop trusting");
    trusted(&mut ui, false);
    ui.press("button", "Trust shop");
    ui.press("button", "Trust folder");
    trusted(&mut ui, true);
    files(&mut ui, "README.md");

    projects(&mut ui);
    ui.press("button", "Change folder shop");
    ui.fill("Folder path", moved.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    ui.press("button", "Use this folder");
    let path = moved.to_str().unwrap().to_owned();
    ui.until("the folder", move |app| {
        app.shared.projects[0].path.as_deref() == Some(&path)
    });
    files(&mut ui, "only here.txt");
    ui.snap("sidebar-files-after-move");

    // It's still the first connection. Nothing else was renewed.
    let now = ui.app().api.clone().unwrap();
    assert!(std::sync::Arc::ptr_eq(&api, &now) && !ui.app().revoked);
    let endpoint = api.endpoint().unwrap().clone();
    ui.act(App::disconnect);
    ui.tokio.block_on(managed.profile.stop(&endpoint)).unwrap();
}

#[test]
fn adding_a_folder_twice() {
    let mut ui = Ui::start();
    let path = ui.server.repository("twice");
    ui.call("project.register", serde_json::json!({"requestId": lil_rune_core::fresh_id(), "path": path, "name": "Twice", "trusted": true}));
    ui.act(|app| app.go(crate::Route::Settings(crate::Section::Projects)));
    ui.until_says("Twice");
    ui.press("button", "Add project");
    ui.fill("Folder path", path.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    ui.rt()
        .accessibility_action_by_role(
            "button",
            "Add project",
            rune::a11y::Action::ScrollIntoView,
            None,
        )
        .ok();
    ui.settle();
    ui.press("button", "Add project");
    ui.until_says("This folder is already a project");
    assert!(!ui.tree().contains("project.bind"));
}

#[test]
fn a_row_that_moves_away_leaves_focus_beside_it() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    let b = done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.said();
    menu(&mut ui, &b);
    ui.space("menuitem", "Archive");
    ui.hears("Archived “Beta”");
    let focus = ui.focused();
    assert!(focus.contains("Alpha"), "{focus}");
    ui.until("the move", |app| {
        app.shared.threads.iter().any(|thread| thread.archived)
    });
    ui.settle();
    menu(&mut ui, &a);
    ui.space("menuitem", "Archive");
    ui.hears("Archived “Alpha”");
    ui.until_focused("New conversation");
    ui.act(|app| {
        app.features.sidebar.problem = Some(lil_rune_core::Failure::Invalid("No.".into()));
    });
    ui.leads("Dismiss", "New conversation");
    ui.fill("Search conversations", "nothing like this");
    ui.until_shown("status", "No matches");
}

#[test]
fn a_new_section_gives_focus_back() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    menu(&mut ui, &a);
    ui.press("menuitem", "Move to section");
    ui.press("menuitem", "New section…");
    ui.key(rune::Key::Escape);
    let focus = ui.focused();
    assert!(focus.contains("Alpha"), "{focus}");
    ui.press("button", "Organize conversations");
    ui.press("menuitem", "New section…");
    ui.key(rune::Key::Escape);
    ui.until_focused("Organize conversations");
    ui.press("button", "Organize conversations");
    ui.press("menuitem", "New section…");
    ui.rt().paste("Later");
    ui.settle();
    ui.said();
    ui.key(rune::Key::Enter);
    ui.hears("Created section “Later”");
    ui.settle();
    let start = std::time::Instant::now();
    while !ui.focused().contains("Later") {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{}",
            ui.focused()
        );
        std::thread::sleep(Duration::from_millis(10));
        ui.settle();
    }
}

/// Words typed after Return, while the first name is being saved.
#[test]
fn a_name_typed_while_the_last_one_saves_is_kept() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Rename");
    ui.fill("Conversation name", "Alpha tw");
    // One key press each, as typed: Return, then the missing letter.
    ui.rt().key(Key::Enter.into());
    ui.rt().frame(1.0 / 60.0);
    assert!(ui.app().features.sidebar.edit.as_ref().unwrap().saving);
    ui.rt().key(Key::Text("o".into()).into());
    ui.rt().frame(1.0 / 60.0);
    assert_eq!(ui.app().features.sidebar.draft.text, "Alpha two");
    ui.until("the first name", |app| {
        app.shared.threads.iter().any(|t| t.title == "Alpha tw")
    });
    let state = &ui.app().features.sidebar;
    assert!(!state.edit.as_ref().unwrap().saving);
    assert_eq!(state.draft.text, "Alpha two");
    assert_eq!(ui.focused(), "Conversation name");
    ui.key(Key::Enter);
    until_rows(&mut ui, &["Alpha two"]);
}

/// A pinned conversation that also belongs to a section.
#[test]
fn no_section_does_something_for_a_pinned_conversation() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    let one = make_section(&ui, "One");
    put_in(&ui, &a, &one);
    update(&ui, &a, json!({"pinned": true}));
    until_rows(&mut ui, &["# Pinned", "Alpha", "# One"]);
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Move to section");
    pick(&mut ui, "menuitemradio", "No section");
    until_rows(&mut ui, &["# One", "# Conversations", "Alpha"]);
}

/// Rename A to "B", and while that's on its way type `then`.
fn rename_while_saving(ui: &mut Ui, id: &str, then: &str) {
    menu(ui, id);
    pick(ui, "menuitem", "Rename");
    ui.fill("Conversation name", "Beta");
    ui.rt().key(Key::Enter.into());
    ui.rt().frame(1.0 / 60.0);
    assert!(ui.app().features.sidebar.edit.as_ref().unwrap().saving);
    ui.rt().key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    ui.rt().key(Key::Text(then.into()).into());
    ui.rt().frame(1.0 / 60.0);
    assert_eq!(ui.app().features.sidebar.draft.text, then);
}

#[test]
fn a_name_changed_back_while_the_last_one_saves_is_kept() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    rename_while_saving(&mut ui, &a, "Alpha");
    ui.until("the first name", |app| {
        app.shared.threads.iter().any(|t| t.title == "Beta")
    });
    assert_eq!(ui.app().features.sidebar.draft.text, "Alpha");
    assert_eq!(ui.focused(), "Conversation name");
    ui.key(Key::Enter);
    for _ in 0..50 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(server_row(&ui, &a)["title"], "Alpha");
}

#[test]
fn a_newer_name_survives_opening_another_editor() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    let other = done(&ui, "Other");
    until_rows(&mut ui, &["Other", "Alpha"]);
    rename_while_saving(&mut ui, &a, "Beta two");
    // Another rename opens before the reply.
    let row = ui.rt().find(&other).unwrap();
    ui.rt().secondary_down(row.0, row.1);
    ui.rt().secondary_up(row.0, row.1);
    for _ in 0..20 {
        ui.rt().frame(1.0 / 60.0);
    }
    let item = ui.rt().find_by_role("menuitem", "Rename").unwrap().rect;
    let at = (item[0] + item[2] / 2.0, item[1] + item[3] / 2.0);
    ui.rt().pointer_move(at.0, at.1);
    ui.rt().pointer_down(at.0, at.1);
    ui.rt().pointer_up(at.0, at.1);
    ui.rt().frame(1.0 / 60.0);
    assert_eq!(ui.app().features.sidebar.parked.len(), 1);
    ui.until("the first name", |app| {
        app.shared.threads.iter().any(|t| t.title == "Beta")
    });
    ui.settle();
    let tree = ui.tree();
    assert!(
        ui.app().features.sidebar.parked.len() == 1 || tree.contains("Beta two"),
        "the newer name is gone without a word"
    );
}

/// Rename a project, then change the name back while that's on its way.
#[test]
fn a_project_name_changed_back_is_kept() {
    let mut ui = Ui::start();
    ui.project("shop");
    ui.project("till");
    ui.until("the projects", |app| app.shared.projects.len() == 2);
    projects(&mut ui);
    ui.press("button", "Rename shop");
    ui.fill("Project name", "store");
    ui.rt().key(Key::Enter.into());
    ui.rt().frame(1.0 / 60.0);
    ui.rt().key(KeyEvent {
        key: Key::Text("a".into()),
        mods: Mods {
            cmd: true,
            ..Mods::default()
        },
    });
    ui.rt().key(Key::Text("shop".into()).into());
    ui.rt().frame(1.0 / 60.0);
    ui.until("the first name", |app| {
        app.shared.projects.iter().any(|p| p.name == "store")
    });
    assert!(ui.tree().contains("Project name"));
    // Another rename opens. The words for the first one should be kept.
    ui.press("button", "Rename till");
    ui.press("button", "Rename store");
    let tree = ui.tree();
    assert!(tree.contains(r#""value":"shop""#), "the newer name is gone");
}

/// A new section's field is cleared while it is made.
#[test]
fn an_emptied_section_name_isnt_suggested() {
    let mut ui = Ui::start();
    done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    ui.rt().update(|app, tx| {
        super::actions::edit(app, super::actions::Subject::NewSection(None), tx);
    });
    ui.fill("New section name", "Work");
    ui.rt().key(Key::Enter.into());
    ui.rt().frame(1.0 / 60.0);
    ui.act(|app| app.features.sidebar.draft = rune::TextEdit::default());
    ui.until("the section", |app| app.features.sidebar.edit.is_none());
    let said: Vec<String> = ui.app().notices.iter().map(|n| n.text.clone()).collect();
    assert!(!said.iter().any(|words| words.contains("“”")), "{said:?}");
}

#[test]
fn a_section_is_managed_by_keyboard() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    let one = make_section(&ui, "One");
    make_section(&ui, "Two");
    put_in(&ui, &a, &one);
    until_rows(&mut ui, &["# One", "Alpha", "# Two"]);
    ui.rt().focus_by_role("button", "One");
    ui.settle();
    let at = ui.focused();
    let hint = ui.described();
    ui.rt().key(KeyEvent {
        key: Key::ContextMenu,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    ui.settle();
    ui.pause();
    ui.snap("section-menu");
    assert!(
        ui.shows("menuitem", "Rename section"),
        "focus {at:?} {hint:?}"
    );
    ui.space("menuitem", "Move down");
    ui.pause();
    let moved = ui.focused();
    ui.rt().focus_by_role("button", "One");
    ui.rt().key(KeyEvent {
        key: Key::ContextMenu,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    ui.settle();
    ui.space("menuitem", "Delete section…");
    ui.space("button", "Delete section");
    ui.until("the end", |app| app.features.sidebar.problem.is_none());
    until_rows(&mut ui, &["# Two", "# Conversations", "Alpha"]);
    ui.pause();
    let deleted = ui.focused();
    assert!(
        !moved.is_empty() && !deleted.is_empty(),
        "moved {moved:?}, deleted {deleted:?}; hint {hint:?}"
    );
}

#[test]
fn a_search_says_what_it_found() {
    let mut ui = Ui::start();
    done(&ui, "Alpha");
    done(&ui, "Beta");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.said();
    ui.fill("Search conversations", "Alp");
    until_rows(&mut ui, &["Alpha"]);
    ui.hears("Found 1 conversation");
}

fn row_menu(ui: &mut Ui, name: &str) {
    let all = ui.rt().elements();
    let row = all
        .iter()
        .find(|e| e.role == "listitem" && e.label.as_deref().is_some_and(|l| l.starts_with(name)));
    let label = row.and_then(|e| e.label.clone()).expect("the row");
    ui.rt().focus_by_role("listitem", &label);
    ui.settle();
    key(ui, Key::ContextMenu);
    ui.pause();
}

#[test]
fn rows_are_moved_by_keyboard() {
    let mut ui = Ui::start();
    done(&ui, "Alpha");
    done(&ui, "Beta");
    done(&ui, "Gamma");
    make_section(&ui, "One");
    until_rows(
        &mut ui,
        &["# One", "# Conversations", "Gamma", "Beta", "Alpha"],
    );
    let mut seen = vec![];
    row_menu(&mut ui, "Beta");
    ui.space("menuitem", "Pin");
    until_rows(
        &mut ui,
        &[
            "# Pinned",
            "Beta",
            "# One",
            "# Conversations",
            "Gamma",
            "Alpha",
        ],
    );
    ui.pause();
    seen.push(("pin", ui.focused()));
    row_menu(&mut ui, "Beta");
    ui.space("menuitem", "Unpin");
    until_rows(
        &mut ui,
        &["# One", "# Conversations", "Gamma", "Beta", "Alpha"],
    );
    ui.pause();
    seen.push(("unpin", ui.focused()));
    row_menu(&mut ui, "Alpha");
    ui.space("menuitem", "Move to section");
    ui.pause();
    ui.space("menuitemradio", "One");
    until_rows(
        &mut ui,
        &["# One", "Alpha", "# Conversations", "Gamma", "Beta"],
    );
    ui.pause();
    seen.push(("section", ui.focused()));
    row_menu(&mut ui, "Alpha");
    ui.space("menuitem", "Rename");
    ui.pause();
    seen.push(("rename", ui.focused()));
    ui.rt().paste("Alphabet");
    key(&mut ui, Key::Enter);
    until_rows(
        &mut ui,
        &["# One", "Alphabet", "# Conversations", "Gamma", "Beta"],
    );
    ui.pause();
    seen.push(("renamed", ui.focused()));
    ui.space("button", "Organize conversations");
    ui.space("menuitemradio", "Project");
    ui.pause();
    seen.push(("group", ui.focused()));
    assert!(seen.iter().all(|(_, at)| !at.is_empty()), "{seen:?}");
}

#[test]
fn an_archived_conversation_is_restored_by_keyboard() {
    let mut ui = Ui::start();
    let a = done(&ui, "Alpha");
    done(&ui, "Beta");
    update(&ui, &a, json!({"archived": true}));
    until_rows(&mut ui, &["Beta", "# Archived"]);
    let heads: Vec<_> = ui
        .rt()
        .elements()
        .iter()
        .filter(|e| e.role == "button")
        .filter_map(|e| e.label.clone())
        .collect();
    let head = heads
        .iter()
        .find(|l| l.starts_with("Archived"))
        .unwrap_or_else(|| panic!("{heads:?}"))
        .clone();
    ui.space("button", &head);
    ui.pause();
    let opened = ui.focused();
    row_menu(&mut ui, "Alpha");
    ui.space("menuitem", "Restore");
    until_rows(&mut ui, &["Beta", "Alpha"]);
    ui.pause();
    let after = ui.focused();
    assert!(
        !opened.is_empty() && !after.is_empty(),
        "opened {opened:?}, restored {after:?}"
    );
}

/// The server takes these folders, says they're trusted, then refuses all use.
#[test]
fn a_folder_the_server_never_opens_is_said_to_be_closed() {
    let mut ui = Ui::start();
    let path = ui.server.repository(".claude/worktrees/shop");
    projects(&mut ui);
    ui.press("button", "Add project");
    ui.fill("Folder path", path.to_str().unwrap());
    ui.press("radio", "Trust this folder");
    assert!(ui.tree().contains("doesn’t open home folders"));
    ui.press("button", "Add project");
    ui.until("the outcome", |app| {
        app.shared.projects.len() == 1 || app.features.sidebar.projects.form.failure.is_some()
    });
    ui.snap("hidden-project");
    ui.act(|app| app.go(Route::New));
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    ui.act(|app| app.show_pane(crate::Pane::Files));
    ui.until_says("the server doesn’t open this folder");
    ui.snap("hidden-files");
}
