//! Answers that come late, or for something that changed meanwhile.

use super::*;
use crate::features::connection::shown_client;
use lil_rune_core::fresh_id;

pub(super) fn threads(ui: &Ui) -> Vec<serde_json::Value> {
    ui.call("thread.list", json!({}))["threads"]
        .as_array()
        .unwrap()
        .clone()
}
pub(super) fn idle(ui: &Ui) {
    wait("idle", || {
        threads(ui).iter().all(|t| t["status"] != "running")
    });
}
fn notices(ui: &mut Ui) -> Vec<String> {
    ui.app().notices.iter().map(|n| n.text.clone()).collect()
}
pub(super) fn rebind(ui: &mut Ui, project: &str, seen: bool) {
    let to = ui.server.repository("private");
    ui.call(
        "project.bind",
        json!({"requestId": fresh_id(), "projectId": project, "path": to, "trusted": true}),
    );
    if seen {
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.until("the new folder", move |app| {
            app.shared.projects[0].path.as_deref() == to.to_str()
        });
    }
}

/// A token without file access outlives a folder change.
#[test]
fn a_working_token_isnt_called_dead() {
    let (mut ui, relay) = through();
    let project = ui.project("shop");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    issue(&mut ui);
    ui.press("checkbox", "Run");
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    relay.set(LOSE_REPLY);
    ui.press("button", "Issue token");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    let body = ui.app().unresolved[0].item.value().unwrap();
    rebind(&mut ui, &project, true);
    ui.settle();
    assert!(
        !ui.tree()
            .contains("a token made before that no longer works")
    );
    ui.press("button", "Get that token");
    ui.until("the token", |app| shown_client(app).is_some());
    // It still works, so it's good that someone can see and revoke it.
    let token = ui.call("client.issue", body)["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let url = ui.server.url.clone();
    ui.tokio
        .block_on(connect_direct(&url, token.into(), None, None))
        .unwrap();
}

/// A reply that first gives access binds the folder the project has then.
#[test]
fn a_first_reply_with_access_isnt_retried_elsewhere() {
    let (mut ui, relay) = through();
    let project = ui.project("shop");
    let made = ui.call(
        "thread.start",
        json!({"requestId": "t", "agent": "fake", "prompt": "hi", "projectId": project}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    idle(&ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("lists", |app| {
        app.shared.projects.len() == 1 && app.shared.threads.len() == 1
    });
    ready(&mut ui);
    let open = id.clone();
    ui.act(move |app| app.open_thread(open));
    ui.until_shown("textbox", "Message");
    ui.until_shown("combobox", "Access");
    ui.press("combobox", "Access");
    ui.press("option", "Edit and run");
    ui.fill("Message", "Delete the build folder");
    ui.settle();
    relay.set(LOSE_REQUEST);
    ui.press("button", "Send");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    rebind(&mut ui, &project, true);
    ui.settle();
    ui.until_says("The project’s folder changed since");
    assert!(!ui.shows("button", "Retry same request"));
}

/// An owner token someone supplied: nothing ends when the folder changes.
#[test]
fn a_shell_isnt_opened_in_another_folder() {
    let (mut ui, relay) = through();
    let project = ui.project("shop");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    relay.set(LOSE_REQUEST);
    let input: lil_rune_core::protocol::OpenTerminal = serde_json::from_value(json!({
        "requestId": fresh_id(), "projectId": project, "columns": 80, "rows": 24}))
    .unwrap();
    let p = project.clone();
    ui.act(move |app| {
        app.send(
            methods::TERMINAL_OPEN,
            input,
            Some(&p),
            "Open a terminal",
            |_, _| {},
        )
    });
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    rebind(&mut ui, &project, true);
    ui.settle();
    ui.until_says("The project’s folder changed since");
    assert!(!ui.shows("button", "Retry same request"));
}

fn held_start(ui: &mut Ui, relay: &Relay) {
    ready(ui);
    ui.fill("Message", "Delete the old invoices");
    relay.set(HOLD_REPLY);
    ui.press("button", "Start");
    wait("the start", || threads(ui).len() == 1);
    relay.set(PASS);
    reconnect(ui, relay);
    ui.until("listed", |app| app.unresolved.len() == 1);
    ui.settle();
    retry(ui, 0);
    ui.until("shown", |app| {
        app.unresolved.is_empty() && app.thread_id().is_some()
    });
}

/// The retry showed it. Then the very first answer arrives, disconnected.
#[test]
fn a_shown_answer_isnt_called_not_shown() {
    let (mut ui, relay) = through();
    held_start(&mut ui, &relay);
    ui.act(App::disconnect);
    relay.set(RELEASE);
    ui.until("the first answer", |app| app.link.running() == 0);
    ui.settle();
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    ui.settle();
    assert!(ui.app().unresolved.is_empty());
}

/// The same for a fork, still connected.
#[test]
fn a_shown_fork_isnt_opened_again() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "t", "agent": "fake", "prompt": "hi"}),
    );
    idle(&ui);
    let (thread, turn) = (
        made["threadId"].as_str().unwrap().to_owned(),
        made["turnId"].clone(),
    );
    ui.act(|app| app.refresh(&Hint::Everything));
    let open = thread.clone();
    ui.act(move |app| app.open_thread(open));
    relay.set(HOLD_REPLY);
    let input: lil_rune_core::protocol::ForkThread = serde_json::from_value(json!({
        "requestId": fresh_id(), "threadId": thread, "turnId": turn, "expectedHeadTurnId": turn}))
    .unwrap();
    ui.act(move |app| {
        app.send(
            methods::THREAD_FORK,
            input,
            None,
            "Fork a conversation",
            |_, _| {},
        )
    });
    wait("the fork", || threads(&ui).len() == 2);
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    ui.until("listed", |app| app.unresolved.len() == 1);
    let open = thread.clone();
    ui.act(move |app| app.open_thread(open));
    ui.settle();
    retry(&mut ui, 0);
    let source = thread.clone();
    ui.until("the fork open", move |app| {
        app.unresolved.is_empty() && app.thread_id() != Some(&*source)
    });
    // Back to the original, to go on there.
    let open = thread.clone();
    ui.act(move |app| app.open_thread(open));
    ui.act(|app| app.notices.clear());
    relay.set(RELEASE);
    for _ in 0..100 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(ui.app().thread_id(), Some(&*thread));
}

/// A late token takes the place of a newer one nobody copied yet.
#[test]
fn a_late_token_never_replaces_a_newer_one() {
    let (mut ui, relay) = through();
    issue(&mut ui);
    relay.set(HOLD_REPLY);
    ui.press("button", "Issue token");
    std::thread::sleep(Duration::from_millis(500));
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    issue(&mut ui);
    ui.press("button", "Issue token");
    ui.until("the newer token", |app| shown_client(app).is_some());
    let newer = shown_client(ui.app());
    relay.set(RELEASE);
    ui.until("the late one", |app| app.unresolved[0].item.confirmed);
    assert_eq!(shown_client(ui.app()), newer);
    ui.press("button", "Done");
    ui.press("button", "Get that token");
    ui.until("the other", |app| shown_client(app).is_some());
    assert_ne!(shown_client(ui.app()), newer);
    ui.until_says("This is from an earlier request.");
    ui.press("button", "Done");
    assert_eq!(shown_client(ui.app()), None);
}

/// As `a_message_confirmed_late_isnt_sent_twice`, on another device.
#[test]
fn a_message_to_another_device_isnt_sent_twice() {
    let host = Server::start();
    let (mut ui, relay) = through();
    let (there, _) = ui.pair(&host, "website");
    ready(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.press("combobox", "Project");
    ui.press("option", "website");
    ui.until_shown("combobox", "Runs on");
    ui.press("combobox", "Runs on");
    ui.press(
        "option",
        &format!("Device {}", there.chars().take(8).collect::<String>()),
    );
    ui.fill("Message", "Delete the old invoices");
    relay.set(HOLD_REPLY);
    ui.press("button", "Start");
    let count = |ui: &Ui| {
        let list = ui.tokio.block_on(host.call("thread.list", json!({})));
        list["threads"].as_array().unwrap().len()
    };
    wait("the start", || count(&ui) == 1);
    std::thread::sleep(Duration::from_millis(300));
    ui.act(App::disconnect);
    relay.set(RELEASE);
    ui.until("the late answer", |app| app.link.running() == 0);
    ui.settle();
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    ready(&mut ui);
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.settle();
    ui.until_says("This was already sent");
    ui.press("button", "Show it");
    ui.until("it shown", |app| app.unresolved.is_empty());
    assert!(!ui.tree().contains("already sent"));
    assert_eq!(count(&ui), 1, "sent twice");
}

/// The answer comes after connecting, before the drafts are read.
#[test]
fn an_answer_before_the_drafts_still_settles_them() {
    let (mut ui, relay) = through();
    ready(&mut ui);
    ui.fill("Message", "Delete the old invoices");
    relay.set(HOLD_REPLY);
    ui.press("button", "Start");
    wait("the start", || threads(&ui).len() == 1);
    // Another server in between, so the drafts are read from disk again.
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the other", |app| app.live);
    let second = Relay::new(&ui.server.url);
    let dir = ui.server.dir.path().to_owned();
    let api = ui
        .tokio
        .block_on(connect_direct(
            &second.url,
            ui.server.token.clone().into(),
            None,
            Some(&dir),
        ))
        .unwrap();
    second.set(HOLD_REPLY);
    ui.act(move |app| app.connected(api));
    assert_eq!(ui.app().unresolved.len(), 1);
    relay.set(RELEASE);
    ui.until("the late answer", |app| app.unresolved[0].item.confirmed);
    second.set(RELEASE);
    ui.until("the stream", |app| app.live);
    second.set(PASS);
    ready(&mut ui);
    ui.until_says("This was already sent");
    ui.press("button", "Show it");
    ui.until("it shown", |app| {
        app.unresolved.is_empty() && app.thread_id().is_some()
    });
}

/// Someone else withdrew trust and gave it back. That ended the token.
#[test]
fn a_dead_token_isnt_offered_as_new() {
    let (mut ui, relay) = through();
    let project = ui.project("shop");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    issue(&mut ui);
    ui.press("checkbox", "Read files");
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    relay.set(LOSE_REPLY);
    ui.press("button", "Issue token");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    let path = ui.app().shared.projects[0].path.clone();
    for trusted in [false, true] {
        ui.call("project.bind", json!({"requestId": fresh_id(), "projectId": project, "path": path, "trusted": trusted}));
    }
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.settle();
    ui.press("button", "Get that token");
    ui.until_says("doesn’t work any more");
    assert_eq!(shown_client(ui.app()), None);
}

/// The same server with another token, which shares the drafts.
#[test]
fn an_answer_for_another_client_is_said() {
    let (mut ui, relay) = through();
    ready(&mut ui);
    ui.fill("Message", "Delete the old invoices");
    relay.set(HOLD_REPLY);
    ui.press("button", "Start");
    wait("the start", || threads(&ui).len() == 1);
    let api = ui
        .tokio
        .block_on(ui.server.scoped(&["read", "run"], None))
        .unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the stream", |app| app.live);
    relay.set(RELEASE);
    for _ in 0..80 {
        ui.settle();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        notices(&mut ui)
            .iter()
            .any(|words| words.starts_with("Confirmed"))
    );
    assert!(!ui.tree().contains("already have been sent"));
}

/// The newer choice is on its way, neither confirmed nor lost.
#[test]
fn a_choice_on_its_way_already_ends_the_older_offer() {
    let (mut ui, relay) = off_while_disconnected();
    ui.settle();
    assert_eq!(ui.call("task.list", json!({}))["enabled"], false);
    ui.until_says("You made a newer choice about this");
    assert!(!ui.shows("button", "Retry same request"));
    relay.set(RELEASE);
}

/// Issue a token with file access for `shop`, losing the reply.
fn lost_token(ui: &mut Ui, relay: &Relay) -> String {
    let project = ui.project("shop");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    issue(ui);
    ui.press("checkbox", "Read files");
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    relay.set(LOSE_REPLY);
    ui.press("button", "Issue token");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    project
}

fn tokens_page(ui: &mut Ui) {
    ui.act(|app| app.go(Route::Settings(Section::Connection)));
    ui.press("radio", "Tokens");
}

/// Nobody knows whether trust changed, so nobody says the token ended.
#[test]
fn a_token_outlives_a_change_that_never_happened() {
    let (mut ui, relay) = through();
    lost_token(&mut ui, &relay);
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
    ui.press("button", "Stop trusting shop");
    relay.set(LOSE_REQUEST);
    ui.press("button", "Stop trusting");
    ui.until("the second loss", |app| app.unresolved.len() == 2);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.act(|app| {
        let change = app.unresolved[1].item.request_id.clone();
        app.checked(&change);
        app.refresh(&Hint::Everything);
    });
    tokens_page(&mut ui);
    ui.press("button", "Get that token");
    ui.until("the token", |app| shown_client(app).is_some());
}

/// A token is only shown on its page. Until then it can be fetched again.
#[test]
fn a_token_waits_until_its_seen() {
    let (mut ui, relay) = through();
    issue(&mut ui);
    relay.set(HOLD_REPLY);
    ui.press("button", "Issue token");
    ui.act(|app| app.go(Route::New));
    relay.set(RELEASE);
    ui.until("the answer", |app| {
        app.unresolved.iter().any(|entry| entry.item.confirmed)
    });
    relay.set(PASS);
    assert_eq!(shown_client(ui.app()), None);
    ui.until_says("Not shown yet: Issue a client token");
    for _ in 0..2 {
        reconnect(&mut ui, &relay);
        ui.until_shown("button", "Show it");
    }
    ui.press("button", "Show it");
    ui.until("the token", |app| shown_client(app).is_some());
    ui.until_says("Copy this token now");
    // Closing it unseen loses nothing.
    ui.key(Key::Escape);
    ui.press("button", "Show it");
    ui.until_shown("button", "Copy token");
    ui.press("button", "Copy token");
    ui.press("button", "Done");
    assert!(ui.app().unresolved.is_empty());
    reconnect(&mut ui, &relay);
    ui.settle();
    assert!(ui.app().unresolved.is_empty(), "it was seen");
}

/// The connection ends while a late token is checked.
#[test]
fn a_token_never_shows_under_another_server() {
    let (mut ui, relay) = through();
    issue(&mut ui);
    relay.set(LOSE_REPLY);
    ui.press("button", "Issue token");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    relay.set(HOLD_REPLY);
    ui.press("button", "Get that token");
    std::thread::sleep(Duration::from_millis(300));
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.act(|app| app.go(Route::Settings(Section::Connection)));
    relay.set(RELEASE);
    ui.until("the other", |app| app.live);
    for _ in 0..50 {
        ui.settle();
        assert_eq!(shown_client(ui.app()), None);
        std::thread::sleep(Duration::from_millis(10));
    }
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    ui.press("button", "Show it");
    ui.until("the token", |app| shown_client(app).is_some());
}

/// The project was no longer trusted by the time someone looked.
#[test]
fn a_token_that_ended_while_waiting_isnt_shown() {
    let (mut ui, relay) = through();
    let project = lost_token(&mut ui, &relay);
    let path = ui.app().shared.projects[0].path.clone();
    reconnect(&mut ui, &relay);
    ui.call(
        "project.bind",
        json!({"requestId": fresh_id(), "projectId": project, "path": path, "trusted": false}),
    );
    ui.until("untrusted", |app| {
        app.shared.projects.first().is_some_and(|p| !p.trusted)
    });
    tokens_page(&mut ui);
    ui.press("button", "Get that token");
    ui.until_says("doesn’t work any more");
    assert_eq!(shown_client(ui.app()), None);
}

/// A folder may have changed unseen while live updates were down.
#[test]
fn nothing_is_retried_while_projects_may_be_out_of_date() {
    let (mut ui, relay) = through();
    let project = ui.project("shop");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    let input: lil_rune_core::protocol::StartThread = serde_json::from_value(json!({
        "requestId": fresh_id(), "agent": "fake", "prompt": "hi",
        "projectId": project, "access": "edit"}))
    .unwrap();
    relay.set(LOSE_REQUEST);
    let owner = project.clone();
    ui.act(move |app| {
        app.send(
            methods::THREAD_START,
            input,
            Some(&owner),
            "Start",
            |_, _| {},
        );
    });
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(LOSE_REPLY);
    rebind(&mut ui, &project, false);
    ui.until("the stream's end", |app| !app.live);
    let id = ui.app().unresolved[0].item.request_id.clone();
    // The folder can't be read, so nothing is sent.
    ui.act(move |app| app.retry(&id));
    ui.until("the failed look", |app| {
        let entry = &app.unresolved[0];
        !entry.retrying && entry.failure.is_some()
    });
    relay.set(PASS);
    ui.until_says("The project’s folder changed since");
    assert!(threads(&ui).is_empty());
}

#[test]
fn a_reply_refused_late_can_be_sent_again() {
    for again in [false, true] {
        let (mut ui, relay) = through();
        let made = ui.call(
            "thread.start",
            json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        idle(&ui);
        ui.act(|app| app.refresh(&Hint::Everything));
        let open = id.clone();
        ui.act(move |app| app.open_thread(open));
        ui.until_shown("button", "Copy answer");
        ui.fill("Message", "again");
        relay.set(HOLD_REPLY);
        // Someone else was first.
        ui.call(
            "turn.start",
            json!({"requestId": "x", "threadId": id, "prompt": "first"}),
        );
        idle(&ui);
        ui.key(Key::Enter);
        std::thread::sleep(Duration::from_millis(500));
        if again {
            relay.set(PASS);
            reconnect(&mut ui, &relay);
        } else {
            ui.act(App::disconnect);
        }
        relay.set(RELEASE);
        ui.until("the refusal", |app| {
            app.notices.iter().any(|notice| notice.text.contains(": "))
        });
        relay.set(PASS);
        if !again {
            reconnect(&mut ui, &relay);
        }
        let open = id.clone();
        ui.act(move |app| app.open_thread(open));
        ui.until_shown("button", "Copy answer");
        ready(&mut ui);
        assert!(!ui.tree().contains("may already have been sent"));
        assert_eq!(crate::features::composer::words(ui.app(), &id), "again");
    }
}

/// Another device has its own folder for the project.
#[test]
fn a_folder_here_never_blocks_work_elsewhere() {
    let host = Server::start();
    let (mut ui, relay) = through();
    let (there, project) = ui.pair(&host, "website");
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    rebind(&mut ui, &project, true);
    let input = serde_json::from_value(json!({
        "requestId": fresh_id(), "ownerId": there, "projectId": project,
        "agent": "fake", "prompt": "hi", "access": "read"}))
    .unwrap();
    relay.set(LOSE_REQUEST);
    ui.act(move |app| {
        app.send(
            methods::REMOTE_THREAD_START,
            input,
            None,
            "Start",
            |_, _| {},
        );
    });
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    let to = ui.server.repository("elsewhere");
    ui.call(
        "project.bind",
        json!({"requestId": fresh_id(), "projectId": project, "path": to, "trusted": true}),
    );
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until_says("folder as it is on that device now");
    assert!(ui.shows("button", "Retry same request"));
}

/// Many notices scroll, so the page and all their buttons stay reachable.
#[test]
fn many_unconfirmed_actions_leave_room_for_the_page() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    idle(&ui);
    relay.set(LOSE_REPLY);
    for n in 0..8 {
        let input: lil_rune_core::protocol::CreateSection =
            serde_json::from_value(json!({"requestId": fresh_id(), "name": format!("S{n}")}))
                .unwrap();
        ui.act(move |app| {
            app.send(
                methods::SECTION_CREATE,
                input,
                None,
                format!("Create section S{n}"),
                |_, _| {},
            );
        });
    }
    ui.until("the losses", |app| app.unresolved.len() == 8);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until_shown("button", "Copy answer");
    for (width, height) in [(760.0, 480.0), (1240.0, 800.0)] {
        ui.resize(width, height);
        ui.hold();
        ui.snap(&format!("recovery-many-{width}"));
        let inside = |at: [f32; 4]| at[1] >= 0.0 && at[1] + at[3] <= height;
        let message = ui.rt().find_all_by_role("textbox", "Message")[0].rect;
        assert!(inside(message), "{message:?}");
        for n in [7, 2] {
            // Tab to it from the one before.
            let id = &ui.app().unresolved[n - 1].item.request_id;
            let card = format!("unresolved-{id}");
            ui.rt().focus_by_role_in(&card, "button", "I checked it");
            ui.key(Key::Tab);
            ui.hold();
            assert_eq!(ui.focused(), "Retry same request");
            let at = ui.rt().find_all_by_role("button", "Retry same request")[n].rect;
            assert!(inside(at), "{n} {at:?}");
        }
        ui.audit();
    }
}

/// One notice, whatever it's about, never hides its buttons or what an
/// approval is for.
#[test]
fn a_lone_unconfirmed_action_shows_its_buttons_and_the_page() {
    for (prompt, waits) in [("hello", "Copy answer"), ("ask", "Allow once")] {
        let (mut ui, relay) = through();
        let project = ui.project("shop");
        let made = ui.call(
            "thread.start",
            json!({"requestId": "s", "projectId": project, "agent": "fake",
                "location": {"kind": "local"}, "access": "edit", "prompt": prompt}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        ui.act(move |app| app.open_thread(id));
        ui.until_shown("button", waits);
        relay.set(LOSE_REPLY);
        ui.act(|app| {
            let input = serde_json::from_value(json!({"requestId": fresh_id(), "name": "S"}));
            let label = format!("Commit “{}” to main", "a long subject ".repeat(8));
            let input: lil_rune_core::protocol::CreateSection = input.unwrap();
            app.send(methods::SECTION_CREATE, input, None, label, |_, _| {});
        });
        ui.until("the loss", |app| app.unresolved.len() == 1);
        relay.set(PASS);
        ui.until("the stream", |app| app.live);
        ui.act(|app| app.show_pane(crate::Pane::Changes));
        for (width, height) in [(900.0, 540.0), (760.0, 480.0)] {
            ui.resize(width, height);
            ui.hold();
            ui.snap(&format!("recovery-alone-{prompt}-{width}"));
            for name in ["Retry same request", "I checked it"] {
                let [_, y, _, high] = ui.rt().find_all_by_role("button", name)[0].rect;
                let end = y + high;
                assert!(end <= 60.0 + height * 0.42 + 2.0, "{name} ends at {end}");
                ui.rt().focus_by_role("button", name);
                ui.until_in_sight();
            }
        }
    }
}
