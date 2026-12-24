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

#[test]
fn confirming_leaves_focus_near_what_was_confirmed() {
    let mut ui = Ui::start();
    section(&mut ui, Section::Tasks);
    ui.space("switch", "Run tasks on this computer");
    focused(&mut ui, "Cancel");
    ui.space("button", "Turn on tasks");
    ui.until_shown("button", "New task");
    focused(&mut ui, "Run tasks on this computer");

    let dir = ui.server.repository("site");
    ui.call(
        "project.register",
        json!({"requestId": fresh_id(), "path": dir, "trusted": false}),
    );
    section(&mut ui, Section::Projects);
    ui.space("button", "Trust site");
    ui.space("button", "Trust folder");
    ui.until_shown("button", "Stop trusting site");
    focused(&mut ui, "Stop trusting site");

    section(&mut ui, Section::Connection);
    ui.press("radio", "Tokens");
    ui.space("checkbox", "Read");
    ui.space("button", "Issue token");
    ui.space("button", "Done");
    let tree = ui.tree();
    let id = tree.split("Revoke client ").nth(1).unwrap();
    let id = id.split('"').next().unwrap().to_owned();
    ui.space("button", &format!("Revoke client {id}"));
    ui.space("button", "Revoke");
    focused(&mut ui, "Client ID");
}

/// A button that turns off while it works would hand the next press to
/// whatever comes after it.
#[test]
fn a_busy_button_keeps_focus() {
    let mut ui = Ui::start();
    section(&mut ui, Section::Accounts);
    for _ in 0..2 {
        ui.space("button", "Check Test agent");
        focused(&mut ui, "Check Test agent");
    }
    section(&mut ui, Section::Connection);
    ui.space("button", "Verify again");
    focused(&mut ui, "Verify again");
}

#[test]
fn setup_moves_focus_with_its_pages() {
    let mut ui = Ui::unconnected(lil_rune_core::testing::Server::start());
    ui.space("button", "Connect to a server");
    focused(&mut ui, "Address");
    ui.space("button", "Connect");
    focused(&mut ui, "Address");
    assert_eq!(ui.described(), "Enter the server’s address.");
    // Nothing answers there, so there's nothing to fill in.
    ui.fill("Address", "http://127.0.0.1:9");
    ui.space("button", "Connect");
    focused(&mut ui, "Token");
    ui.rt().paste("secret");
    ui.settle();
    ui.space("button", "Connect");
    ui.until_says("Nothing is answering at this address");
    focused(&mut ui, "Connect");
    ui.space("button", "Back");
    focused(&mut ui, "Connect to a server");
    ui.space("button", "Use this Mac");
    focused(&mut ui, "Start server");
}

/// Hearing only a button's name should be enough to know what it changes.
#[test]
fn things_that_share_a_name_are_told_apart() {
    let mut ui = Ui::start();
    let mut paths = vec![];
    for place in ["one", "two"] {
        let dir = ui.server.dir.path().canonicalize().unwrap();
        let dir = dir.join(place).join("site");
        std::fs::create_dir_all(&dir).unwrap();
        ui.call(
            "project.register",
            json!({"requestId": fresh_id(), "path": dir, "trusted": true}),
        );
        paths.push(dir.to_str().unwrap().to_owned());
    }
    for agent in ["codex", "claude"] {
        ui.call(
            "account.save",
            json!({"requestId": fresh_id(), "agent": agent, "auth": "subscription", "name": "Work"}),
        );
    }
    section(&mut ui, Section::Projects);
    for path in &paths {
        ui.until_shown("button", &format!("Stop trusting site, {path}"));
    }
    ui.press("button", &format!("Stop trusting site, {}", paths[1]));
    assert!(ui.app().confirm.as_ref().unwrap().body.contains(&paths[1]));
    ui.press("button", "Cancel");
    section(&mut ui, Section::Accounts);
    ui.until_shown("button", "Remove Work, Codex, Subscription");
    ui.until_shown("button", "Remove Work, Claude Code, Subscription");
}

/// A shortcut mustn't close a form with words in it.
#[test]
fn shortcuts_wait_for_an_open_form() {
    let mut ui = Ui::start();
    section(&mut ui, Section::Accounts);
    ui.press("button", "Add account");
    ui.fill("Name", "Work");
    ui.rt().key(rune::KeyEvent {
        key: Key::Text("n".into()),
        mods: rune::Mods {
            cmd: true,
            ..rune::Mods::default()
        },
    });
    ui.settle();
    assert_eq!(ui.app().route, Route::Settings(Section::Accounts));
    assert!(ui.shows("textbox", "Name"));
}

#[test]
fn starting_a_conversation_leaves_focus_where_the_reply_goes() {
    let mut ui = Ui::start();
    ui.until("the lists", |app| {
        !app.shared.agents.is_empty() && app.shared.preferences.is_some()
    });
    ui.until_shown("textbox", "Message");
    ui.fill("Message", "hello");
    ui.space("button", "Start");
    ui.until("the conversation", |app| app.thread().is_some());
    ui.until_focused("Message");
}

/// Nothing gets a press meant for a control that just went away.
#[test]
fn focus_is_let_go_and_tab_goes_on_nearby() {
    let mut ui = Ui::start();
    ui.project("shop");
    section(&mut ui, Section::Projects);
    ui.until_shown("button", "Add project");
    ui.space("button", "Add project");
    focused(&mut ui, "Folder path");
    // The project list comes back without the form, as after a reconnect.
    ui.act(|app| {
        app.features.sidebar = Default::default();
    });
    assert_eq!(ui.focused(), "");
    ui.key(Key::Text(" ".into()));
    assert!(
        !ui.shows("textbox", "Folder path"),
        "a space opened it again"
    );
    ui.key(Key::Tab);
    assert_eq!(ui.focused(), "Add project");
}

#[test]
fn a_saved_name_or_folder_gives_focus_back() {
    let mut ui = Ui::start();
    ui.project("shop");
    section(&mut ui, Section::Projects);
    ui.until_shown("button", "Rename shop");
    for key in [Key::Enter, Key::Escape] {
        ui.space("button", "Rename shop");
        focused(&mut ui, "Project name");
        ui.key(key);
        ui.until_focused("Rename shop");
    }
    let folder = ui.server.dir.path().canonicalize().unwrap().join("till");
    std::fs::create_dir(&folder).unwrap();
    ui.space("button", "Add project");
    focused(&mut ui, "Folder path");
    ui.fill("Folder path", folder.to_str().unwrap());
    ui.press("radio", "Don’t trust it yet");
    ui.space("button", "Add project");
    ui.until_shown("button", "Rename till");
    ui.until_focused("Add project");
}

/// Pictures of where focus is drawn in the sidebar.
#[test]
fn the_sidebar_shows_which_row_has_focus() {
    let mut ui = Ui::start();
    for name in ["one", "two"] {
        ui.call(
            "thread.start",
            json!({"requestId": name, "agent": "fake", "access": "none", "prompt": name}),
        );
    }
    ui.call("section.create", json!({"requestId": "s", "name": "Work"}));
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    ui.until("both", |app| app.shared.threads.len() == 2);
    ui.resize(900.0, 540.0);
    let to = |ui: &mut Ui, name: &str| {
        for _ in 0..40 {
            if ui.focused().starts_with(name) {
                return;
            }
            ui.key(Key::Tab);
        }
        panic!("Tab never reaches {name}");
    };
    to(&mut ui, "Work");
    ui.key(Key::End);
    ui.snap("focus-row");
    ui.key(Key::Enter);
    ui.until("the conversation", |app| app.thread_id().is_some());
    ui.until_shown("textbox", "Message");
    let open = ui.app().thread().unwrap().title.clone();
    to(&mut ui, &open);
    ui.snap("focus-open-row");
    ui.key(Key::Home);
    ui.snap("focus-heading");
}

/// Start a conversation and wait for its answer.
fn answered(ui: &mut Ui) {
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(|app| app.open_thread(id));
    ui.until_shown("button", "Copy answer");
    ui.act(|app| app.notices.clear());
}

#[test]
fn a_fifth_notice_never_takes_away_the_one_in_use() {
    let mut ui = Ui::start();
    answered(&mut ui);
    ui.act(|app| app.notify("First notice"));
    assert!(ui.tab_reaches("Close notice"));
    for name in ["Second", "Third", "Fourth", "Fifth"] {
        ui.act(|app| app.notify(format!("{name} notice")));
    }
    let left: Vec<_> = ui.app().notices.iter().map(|n| n.text.clone()).collect();
    assert_eq!(left.len(), 4);
    assert_eq!(left[0], "First notice");
    assert_eq!(left[1], "Third notice");
    assert_eq!(ui.focused(), "Close notice");
}

#[test]
fn a_notice_waits_for_whoever_is_on_it() {
    let mut ui = Ui::start();
    answered(&mut ui);
    ui.rt().poll = crate::shell::spec().poll;
    let pass = |ui: &mut Ui, seconds: u32| {
        for _ in 0..seconds * 10 {
            ui.rt().frame(0.1);
        }
    };
    ui.act(|app| app.notify("First notice"));
    ui.act(|app| app.notify("Second notice"));
    ui.settle();
    assert!(ui.tab_reaches("Close notice"));
    pass(&mut ui, 20);
    assert_eq!(ui.app().notices.len(), 1, "only the one in use stays");
    // Closing one goes on to the next, and the last leads back to the page.
    ui.act(|app| app.notify("Third notice"));
    ui.settle();
    ui.key(Key::Text(" ".into()));
    ui.until_focused("Close notice");
    assert_eq!(ui.app().notices.len(), 1);
    ui.key(Key::Text(" ".into()));
    ui.until("the end", |app| app.notices.is_empty());
    for _ in 0..20 {
        ui.settle();
    }
    // Back to where Tab came from, never to the message box by itself.
    assert_eq!(ui.focused(), "Hide sidebar");
    // The pointer holds one too.
    ui.act(|app| app.notify("Fourth notice"));
    pass(&mut ui, 1);
    let [x, y, ..] = ui.rt().find_all_by_role("status", "Fourth notice")[0].rect;
    ui.rt().pointer_move(x + 20.0, y + 10.0);
    pass(&mut ui, 20);
    assert_eq!(ui.app().notices.len(), 1);
    ui.rt().pointer_move(300.0, 200.0);
    pass(&mut ui, 20);
    assert!(ui.app().notices.is_empty());
}

#[test]
fn grouping_the_sidebar_is_said() {
    let mut ui = Ui::start();
    ui.project("Website");
    ui.act(|app| app.go(Route::New));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.space("button", "Organize conversations");
    ui.key(Key::Down);
    ui.snap("focus-menu");
    ui.key(Key::Enter);
    ui.hears("Grouped by project");
    ui.space("combobox", "Project");
    ui.key(Key::Down);
    ui.snap("focus-select");
    ui.key(Key::Escape);
    answered(&mut ui);
    assert!(ui.tab_reaches("Send"));
    ui.snap("focus-off");
}

/// A focus ring needs room at the edges of what scrolls.
#[test]
fn pages_scroll_far_enough_to_show_the_ring() {
    let mut ui = Ui::start();
    ui.project("Website");
    ui.resize(760.0, 480.0);
    let mut cut = vec![];
    for (place, name) in Section::ALL {
        section(&mut ui, place);
        // Wait for what the page loads.
        for _ in 0..40 {
            ui.settle();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let mut seen = vec![];
        for _ in 0..80 {
            ui.key(Key::Tab);
            for _ in 0..40 {
                ui.rt().frame(1.0 / 60.0);
            }
            let mut path = String::new();
            ui.rt().update(|_, tx| {
                path = tx.focused_path().unwrap_or_default().to_owned();
            });
            if seen.contains(&path) {
                break;
            }
            seen.push(path.clone());
            let page = format!("settings-{place:?}");
            let all = ui.rt().elements();
            let find = |wanted: &dyn Fn(&str) -> bool| {
                let mut all = all.iter();
                all.find(|e| wanted(&e.path)).map(|e| e.rect)
            };
            let (Some([_, y, _, high]), Some([_, top, _, tall])) = (
                find(&|p| p == path),
                find(&|p| p.ends_with(&page) && path.starts_with(p)),
            ) else {
                continue;
            };
            if high < tall && (y < top + 2.0 || y + high + 2.0 > top + tall) {
                cut.push(format!("{name}: {}", ui.focused()));
            }
        }
        assert!(
            seen.iter()
                .any(|path| path.contains(&format!("settings-{place:?}/"))),
            "{name}"
        );
    }
    ui.snap("focus-edge");
    assert!(cut.is_empty(), "{cut:#?}");
}
