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
    testing::{LossyProxy, Server},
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
            "Computer abcdef-1: b",
            "Computer abcdef-2: e"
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
    until_rows(
        &mut ui,
        &["# Pinned", "Alpha two", "# Conversations", "Beta"],
    );
    menu(&mut ui, &a);
    pick(&mut ui, "menuitem", "Unpin");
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
    pick(&mut ui, "menuitem", "Move up");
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
    ui.press("button", "Add project");
    assert!(!ui.sent("project.register"));
    ui.press("radio", "Don’t trust it yet");
    ui.press("button", "Add project");
    assert!(ui.tree().contains("full path"));
    ui.audit();

    ui.press("button", "Choose folder…");
    assert!(ui.rt().file_dialog().is_some());
    ui.rt().resolve_file_dialog(Some(path.clone())).unwrap();
    ui.settle();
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
        app.features.sidebar.projects.failure.is_some()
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
    let mut ui = Ui::start();
    done(&ui, "Alpha");
    until_rows(&mut ui, &["Alpha"]);
    ui.server.stop();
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
