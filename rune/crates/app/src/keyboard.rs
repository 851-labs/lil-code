//! Where keyboard focus goes when the control that had it disappears, and what
//! a click on something floating reaches.

#![allow(clippy::unwrap_used)]

use crate::{Route, Section, testing::Ui};
use lil_rune_core::fresh_id;
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

fn section(ui: &mut Ui, section: Section) {
    ui.act(move |app| app.go(Route::Settings(section)));
}

/// Settle until this control has focus.
#[track_caller]
fn focused(ui: &mut Ui, name: &str) {
    for _ in 0..200 {
        if ui.focused() == name {
            return;
        }
        ui.settle();
    }
    panic!("focus is on “{}”, not “{name}”", ui.focused());
}

fn tasks(ui: &mut Ui) {
    ui.project("Website");
    ui.call(
        "task.configure",
        json!({"requestId": fresh_id(), "enabled": true}),
    );
    section(ui, Section::Tasks);
}

#[test]
fn a_click_on_a_notice_stays_there() {
    let mut ui = Ui::start();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(|app| app.open_thread(id.clone()));
    ui.until("the first turn", |app| {
        app.thread()
            .is_some_and(|t| t.status.activity() == lil_rune_core::model::Activity::Finished)
    });
    ui.act(|app| app.notices.clear());
    ui.fill("Message", "not finished");
    ui.act(|app| app.notify("“Which database?” is waiting for you"));
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
    let [x, y, w, h] = ui.rt().find_all_by_role("button", "Send")[0].rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    let [left, top, wide, high] = ui
        .rt()
        .find_all_by_role("status", "“Which database?” is waiting for you")[0]
        .rect;
    assert!(
        (left..left + wide).contains(&x) && (top..top + high).contains(&y),
        "the notice no longer covers Send, so this checks nothing"
    );
    ui.rt().pointer_move(x, y);
    ui.rt().pointer_down(x, y);
    ui.rt().pointer_up(x, y);
    ui.settle();
    assert!(!ui.sent("turn.start"));
    assert!(ui.tree().contains("not finished"));
}

#[test]
fn new_task_never_leaves_focus_on_the_main_switch() {
    let mut ui = Ui::start();
    tasks(&mut ui);
    ui.space("button", "New task");
    focused(&mut ui, "Prompt");
    let space = || KeyEvent {
        key: Key::Text(" ".into()),
        mods: Mods::default(),
    };
    ui.rt().key(space());
    ui.rt().key_up(space());
    ui.settle();
    assert_eq!(ui.call("task.list", json!({}))["enabled"], true);
    ui.space("button", "Cancel");
    focused(&mut ui, "New task");
}

#[test]
fn creating_an_empty_task_goes_to_what_is_missing() {
    let mut ui = Ui::start();
    tasks(&mut ui);
    ui.press("button", "New task");
    ui.space("button", "Create task");
    focused(&mut ui, "Prompt");
    for _ in 0..60 {
        ui.rt().frame(1.0 / 60.0);
    }
    let [_, y, _, h] = ui.rt().find_all_by_role("textbox", "Prompt")[0].rect;
    assert!(
        y > 0.0 && y + h < 800.0,
        "the prompt is out of sight at {y}"
    );
}

#[test]
fn forms_take_focus_and_give_it_back() {
    let mut ui = Ui::start();
    ui.project("shop");
    section(&mut ui, Section::Projects);
    for (opener, field) in [
        ("Add project", "Folder path"),
        ("Change folder shop", "Folder path"),
        ("Rename shop", "Project name"),
    ] {
        ui.until_shown("button", opener);
        ui.space("button", opener);
        focused(&mut ui, field);
        ui.space("button", "Cancel");
        focused(&mut ui, opener);
    }
    section(&mut ui, Section::Tools);
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    ui.until_shown("button", "Add connection");
    ui.space("button", "Add connection");
    focused(&mut ui, "Program");
    ui.space("button", "Cancel");
    focused(&mut ui, "Add connection");
}
