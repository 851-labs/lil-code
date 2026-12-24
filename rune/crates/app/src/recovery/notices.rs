//! Notices that come and go above a page leave the page alone.

use super::*;
use lil_rune_core::fresh_id;

fn frames(ui: &mut Ui, count: usize) {
    for _ in 0..count {
        ui.rt().frame(1.0 / 60.0);
    }
}

/// Let the app act between frames, as its window does.
fn window(ui: &mut Ui, width: f32, height: f32) {
    ui.rt().poll = crate::shell::spec().poll;
    ui.resize(width, height);
    frames(ui, 60);
}

/// Lose what became of a new section, with these words in its notice.
fn lose(ui: &mut Ui, relay: &Relay, label: &str) {
    let (count, label) = (ui.app().unresolved.len() + 1, label.to_owned());
    relay.set(LOSE_REQUEST);
    ui.act(|app| {
        let input = json!({"requestId": fresh_id(), "name": "S"});
        let input: lil_rune_core::protocol::CreateSection = serde_json::from_value(input).unwrap();
        app.send(methods::SECTION_CREATE, input, None, label, |_, _| {});
    });
    ui.until("the loss", |app| app.unresolved.len() == count);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    frames(ui, 60);
}

fn tab_to(ui: &mut Ui, name: &str) {
    for _ in 0..80 {
        if ui.focused() == name {
            return frames(ui, 40);
        }
        ui.key(Key::Tab);
    }
    panic!("Tab never reaches {name}");
}

/// How far the conversation is scrolled.
fn place(ui: &mut Ui) -> f64 {
    let log = ui.rt().find_all_by_role("log", "Conversation");
    ui.rt().scroll_offset_f64(&log[0].path).unwrap().1
}

#[test]
fn a_notice_keeps_the_place_in_a_conversation() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "line\n\n".repeat(120)}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until_shown("button", "Copy answer");
    window(&mut ui, 900.0, 540.0);
    // Each step lays out more of a long answer.
    while place(&mut ui) < 1500.0 {
        ui.settle();
    }
    let end = place(&mut ui);
    ui.rt().pointer_move(600.0, 200.0);
    ui.rt().wheel(600.0, 200.0, 1000.0);
    frames(&mut ui, 60);
    let reading = place(&mut ui);
    assert!(reading > 100.0 && reading < end - 500.0, "{end} {reading}");
    lose(&mut ui, &relay, "Create section");
    assert!((place(&mut ui) - reading).abs() < 1.0, "{}", place(&mut ui));
    ui.press("button", "I checked it");
    frames(&mut ui, 60);
    assert!((place(&mut ui) - reading).abs() < 1.0, "{}", place(&mut ui));
}

#[test]
fn a_notice_keeps_focus_in_settings() {
    let (mut ui, relay) = through();
    ui.project("Website");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| !app.shared.projects.is_empty());
    window(&mut ui, 900.0, 540.0);
    for (section, name) in [
        (Section::General, "Shortcut: Go back"),
        (Section::Projects, "Rename Website"),
    ] {
        ui.act(move |app| app.go(Route::Settings(section)));
        ui.until_shown("button", name);
        tab_to(&mut ui, name);
        lose(&mut ui, &relay, "Create section");
        assert_eq!(ui.focused(), name);
        let id = ui.app().unresolved[0].item.request_id.clone();
        ui.act(move |app| app.checked(&id));
        frames(&mut ui, 60);
        assert_eq!(ui.focused(), name);
    }
}

#[test]
fn a_second_notice_leaves_focus_on_the_first() {
    let (mut ui, relay) = through();
    window(&mut ui, 900.0, 540.0);
    lose(&mut ui, &relay, "Create one");
    ui.rt().focus_by_role("button", "I checked it");
    ui.settle();
    lose(&mut ui, &relay, "Create two");
    assert_eq!(ui.focused(), "I checked it");
    let second = ui.app().unresolved[1].item.request_id.clone();
    ui.act(move |app| app.checked(&second));
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "I checked it");
}

#[test]
fn the_hidden_words_of_a_notice_can_be_read_by_keyboard() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "ask"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until_shown("button", "Allow once");
    window(&mut ui, 760.0, 480.0);
    let label = format!("Commit “{}” to main", "a long subject ".repeat(8));
    lose(&mut ui, &relay, &label);
    assert!(ui.app().clipped);
    ui.rt().focus_by_role("button", "Retry same request");
    ui.settle();
    ui.rt().key(KeyEvent {
        key: Key::Tab,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    });
    frames(&mut ui, 40);
    assert!(
        ui.focused().starts_with("Not confirmed"),
        "{}",
        ui.focused()
    );
    let place = |ui: &mut Ui| {
        let mut all = ui.rt().elements().into_iter();
        all.find(|e| e.path.ends_with("/note")).unwrap().rect[1]
    };
    let before = place(&mut ui);
    ui.snap("recovery-words");
    ui.key(Key::End);
    frames(&mut ui, 60);
    assert!(place(&mut ui) < before - 20.0);
    ui.snap("recovery-words-end");
    ui.audit();
    // A bigger window shows them all, and doesn't take focus away.
    window(&mut ui, 1600.0, 1100.0);
    frames(&mut ui, 40);
    assert!(!ui.app().clipped);
    assert!(ui.focused().starts_with("Not confirmed"));
    // Short words fit, and add no Tab stop.
    ui.press("button", "I checked it");
    ui.resize(1240.0, 800.0);
    lose(&mut ui, &relay, "Create one");
    assert!(!ui.app().clipped);
}

#[test]
fn a_lost_change_in_the_sidebar_has_one_notice() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the conversation", |app| app.shared.threads.len() == 1);
    relay.set(LOSE_REPLY);
    ui.act(move |app| crate::features::sidebar::actions::pin(app, &id, true));
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.settle();
    let all = ui.rt().elements();
    assert_eq!(all.iter().filter(|e| e.path.ends_with("/note")).count(), 1);
    assert!(!all.iter().any(|e| e.path.contains("sidebar-problem")));
}

/// A draft with focus, and this many notices about lost sections.
fn drafting(count: usize) -> (Ui, Relay) {
    let (mut ui, relay) = through();
    window(&mut ui, 1240.0, 800.0);
    ui.fill("Message", "draft");
    for n in 0..count {
        lose(&mut ui, &relay, &format!("Create {n}"));
    }
    assert_eq!(ui.focused(), "Message");
    (ui, relay)
}

fn focus(ui: &mut Ui, button: &str, at: usize) {
    let id = ui.app().unresolved[at].item.request_id.clone();
    let key = format!("{button}-{id}");
    ui.rt().update(move |_, tx| tx.focus(key, true));
    frames(ui, 5);
}

/// Press the first notice's retry, and leave the answer on its way.
fn waiting(ui: &mut Ui, relay: &Relay) {
    focus(ui, "retry", 0);
    relay.set(HOLD_REPLY);
    ui.key(Key::Text(" ".into()));
    frames(ui, 5);
}

#[test]
fn an_answer_leaves_focus_on_another_notice() {
    let (mut ui, relay) = drafting(2);
    waiting(&mut ui, &relay);
    focus(&mut ui, "dismiss", 1);
    relay.set(RELEASE);
    ui.until("the answer", |app| app.unresolved.len() == 1);
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "I checked it");

    let (mut ui, relay) = drafting(1);
    waiting(&mut ui, &relay);
    ui.act(|app| app.notify("Something else"));
    ui.rt().focus_by_role("button", "Close notice");
    frames(&mut ui, 5);
    relay.set(RELEASE);
    ui.until("the answer", |app| app.unresolved.is_empty());
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "Close notice");
}

#[test]
fn a_settled_notice_never_brings_focus_to_someone_who_let_go() {
    let (mut ui, _relay) = drafting(1);
    focus(&mut ui, "dismiss", 0);
    ui.let_go();
    ui.click("button", "I checked it");
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "");

    let (mut ui, relay) = drafting(1);
    waiting(&mut ui, &relay);
    ui.let_go();
    relay.set(RELEASE);
    ui.until("the answer", |app| app.unresolved.is_empty());
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "");
}

#[test]
fn a_retry_settled_elsewhere_or_refused_gives_focus_back() {
    // The page itself noticed that it worked.
    let (mut ui, relay) = drafting(1);
    waiting(&mut ui, &relay);
    let id = ui.app().unresolved[0].item.request_id.clone();
    ui.act(move |app| app.dismiss(&id));
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "Message");
    relay.set(RELEASE);

    let (mut ui, tap) = tapped(Server::start());
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    let open = id.clone();
    ui.act(move |app| app.open_thread(open));
    ui.until_shown("button", "Copy answer");
    window(&mut ui, 1240.0, 800.0);
    tap.set("turn.start", Act::LoseRequest);
    ui.fill("Message", "again");
    ui.key(Key::Enter);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    ui.until("the stream", |app| app.live);
    // The conversation went on without it.
    ui.call(
        "turn.start",
        json!({"requestId": "o", "threadId": id, "prompt": "theirs"}),
    );
    wait("their turn", || {
        let now = ui.call("thread.read", json!({"threadId": id}));
        now["thread"]["status"] == "completed"
    });
    ui.rt().focus_by_role("textbox", "Search conversations");
    frames(&mut ui, 5);
    focus(&mut ui, "retry", 0);
    ui.key(Key::Text(" ".into()));
    ui.until("the refusal", |app| app.unresolved.is_empty());
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "Search conversations");
}

#[test]
fn the_first_of_two_retries_gives_focus_back_too() {
    let (mut ui, relay) = drafting(2);
    ui.rt().focus_by_role("textbox", "Search conversations");
    frames(&mut ui, 5);
    waiting(&mut ui, &relay);
    focus(&mut ui, "retry", 1);
    ui.key(Key::Text(" ".into()));
    frames(&mut ui, 5);
    focus(&mut ui, "retry", 0);
    relay.set(RELEASE);
    ui.until("both", |app| app.unresolved.is_empty());
    frames(&mut ui, 60);
    assert_eq!(ui.focused(), "Search conversations");
}

/// The banner goes without a sound, so someone who can't see it hears why.
#[test]
fn coming_back_by_itself_is_heard() {
    let (mut ui, tap) = tapped(Server::start());
    ui.until("the stream", |app| app.live);
    ui.said();
    tap.set("/events", Act::LoseReply);
    ui.project("shop");
    ui.until("the drop", |app| !app.live && app.stream_failure.is_some());
    tap.pass();
    ui.until("the stream", |app| app.live);
    ui.hears("Connected again.");
}
