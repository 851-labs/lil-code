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

#[track_caller]
fn on(ui: &mut Ui, thread: &str) {
    assert_eq!(ui.app().thread_id(), Some(thread));
}

#[test]
fn conversations_are_walked_and_revisited_from_the_keyboard() {
    let mut ui = Ui::start();
    let start = |prompt: &str| {
        let made = ui.call(
            "thread.start",
            json!({"requestId": prompt, "agent": "fake", "access": "none", "prompt": prompt}),
        );
        made["threadId"].as_str().unwrap().to_owned()
    };
    for prompt in ["one", "two", "three"] {
        start(prompt);
    }
    // Finishing a turn moves its conversation, so wait for them all.
    ui.until("the list", |app| {
        let done = |t: &lil_rune_core::model::Thread| {
            t.status.activity() == lil_rune_core::model::Activity::Finished
        };
        crate::features::sidebar::listed(app).count() == 3 && app.shared.threads.iter().all(done)
    });
    let ids: Vec<String> = crate::features::sidebar::listed(ui.app())
        .map(str::to_owned)
        .collect();
    let press = |ui: &mut Ui, key: char, shift: bool| {
        ui.rt().key(KeyEvent {
            key: Key::Command(key),
            mods: Mods {
                cmd: true,
                logo: true,
                shift,
                ..Mods::default()
            },
        });
        ui.settle();
    };

    // Typed text and its keyboard focus don't get in the way.
    ui.fill("Message", "half a thought");
    press(&mut ui, ']', true);
    on(&mut ui, &ids[0]);
    focused(&mut ui, "Message");
    press(&mut ui, ']', true);
    on(&mut ui, &ids[1]);
    press(&mut ui, '3', false);
    on(&mut ui, &ids[2]);
    // The ends stop, and a place with nothing in it does nothing.
    press(&mut ui, ']', true);
    press(&mut ui, '9', false);
    on(&mut ui, &ids[2]);
    press(&mut ui, '[', true);
    on(&mut ui, &ids[1]);

    press(&mut ui, '[', false);
    on(&mut ui, &ids[2]);
    press(&mut ui, '[', false);
    press(&mut ui, '[', false);
    on(&mut ui, &ids[0]);
    press(&mut ui, '[', false);
    assert_eq!(ui.app().route, Route::New);
    assert!(ui.tree().contains("half a thought"));
    press(&mut ui, '[', false);
    assert_eq!(ui.app().route, Route::New);
    press(&mut ui, ']', false);
    on(&mut ui, &ids[0]);

    // Going somewhere new forgets the way forward.
    section(&mut ui, Section::Tasks);
    press(&mut ui, ']', false);
    assert_eq!(ui.app().route, Route::Settings(Section::Tasks));
    press(&mut ui, '[', false);
    on(&mut ui, &ids[0]);
    press(&mut ui, ']', false);
    // Announcements take turns.
    let mut said = vec![];
    for _ in 0..60 {
        said.append(&mut ui.said());
        ui.settle();
    }
    assert!(said.iter().any(|w| w == "Tasks settings"), "{said:?}");
    focused(&mut ui, "Tasks");

    // Nothing moves behind a question, or after the server is gone.
    ui.act(|app| {
        app.ask(crate::app::Confirm {
            title: "Sure?".into(),
            body: "Really.".into(),
            action: "Yes".into(),
            danger: false,
            run: Box::new(|_| {}),
        });
    });
    press(&mut ui, '[', false);
    assert_eq!(ui.app().route, Route::Settings(Section::Tasks));
    ui.act(|app| {
        app.confirm = None;
        app.disconnect();
        assert!(!app.back() && !app.forward());
    });
}
