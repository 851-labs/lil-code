//! What a person went on to do while an answer was on its way.

use super::{late::*, *};
use crate::features::{
    composer::{new_words, words},
    connection::shown_client,
};
use lil_rune_core::fresh_id;
use std::os::unix::fs::PermissionsExt;

fn again(ui: &mut Ui, tap: &Tap) {
    let dir = ui.server.dir.path().to_owned();
    let token = ui.server.token.clone().into();
    let api = connect_direct(&tap.url, token, None, Some(&dir));
    let api = ui.tokio.block_on(api).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the stream", |app| app.live);
    ready(ui);
}

fn elsewhere(ui: &mut Ui) {
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the other server", |app| app.live);
}

fn projects(ui: &mut Ui, names: &[&str]) -> Vec<String> {
    let made = names.iter().map(|name| ui.project(name)).collect();
    let count = names.len();
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the projects", move |app| {
        app.shared.projects.len() == count
    });
    ready(ui);
    made
}

fn choose(ui: &mut Ui, menu: &str, option: &str) {
    ui.press("combobox", menu);
    ui.press("option", option);
}

fn typed(ui: &mut Ui, words: &str) {
    for letter in words.chars() {
        ui.key(Key::Text(letter.to_string()));
    }
}

fn opened(ui: &mut Ui) -> String {
    ui.until("the conversation", |app| app.thread_id().is_some());
    ui.app().thread_id().unwrap().to_owned()
}

/// A conversation whose first turn is over.
fn finished(ui: &mut Ui) -> String {
    ready(ui);
    ui.fill("Message", "hello");
    ui.key(Key::Enter);
    let id = opened(ui);
    idle(ui);
    ui.until_shown("button", "Copy answer");
    id
}

fn heard(ui: &mut Ui, words: &'static str) {
    ui.until(words, move |app| {
        app.notices.iter().any(|notice| notice.text.contains(words))
    });
}

/// The app was told that something changed, but hasn't read the folder yet.
#[test]
fn a_retry_asks_where_the_project_is_now() {
    for act in [Act::HoldReply, Act::LoseReply] {
        let (mut ui, tap) = tapped(Server::start());
        let project = projects(&mut ui, &["shop"]).remove(0);
        choose(&mut ui, "Project", "shop");
        ui.press("radio", "Read only");
        ui.fill("Message", "Read the notes");
        tap.set("thread.start", Act::LoseRequest);
        ui.press("button", "Start");
        ui.until("the loss", |app| app.unresolved.len() == 1);
        tap.set("project.list", act);
        rebind(&mut ui, &project, false);
        ui.press("button", "Retry same request");
        std::thread::sleep(Duration::from_millis(300));
        ui.settle();
        assert!(threads(&ui).is_empty(), "{act:?}");
        tap.pass();
        if act == Act::LoseReply {
            ui.until("the failed look", |app| !app.unresolved[0].retrying);
            ui.press("button", "Retry same request");
        }
        ui.until_says("The project’s folder changed since");
        ui.settle();
        assert!(threads(&ui).is_empty(), "{act:?}");
        assert!(!ui.shows("button", "Retry same request"));
    }
}

/// Its folder isn't known, so a retry could go anywhere.
#[test]
fn a_reply_in_an_unlisted_conversation_knows_its_folder() {
    let (mut ui, tap) = tapped(Server::start());
    let project = projects(&mut ui, &["shop"]).remove(0);
    choose(&mut ui, "Project", "shop");
    ui.fill("Message", "hi");
    tap.set("thread.list", Act::HoldReply);
    ui.press("button", "Start");
    opened(&mut ui);
    idle(&ui);
    ui.until_shown("button", "Copy answer");
    assert!(ui.app().shared.threads.is_empty());
    choose(&mut ui, "Access", "Read only");
    ui.fill("Message", "Read the notes");
    tap.set("turn.start", Act::LoseRequest);
    ui.press("button", "Send");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    rebind(&mut ui, &project, true);
    ui.until_says("The project’s folder changed since");
    assert!(!ui.shows("button", "Retry same request"));
}

/// Spending on a key is chosen again for each conversation.
#[test]
fn a_billed_account_is_let_go_after_a_retry() {
    let dir = tempfile::tempdir().unwrap();
    let codex = dir.path().join("codex");
    std::fs::write(&codex, "#!/bin/sh\necho codex-cli 0.1\n").unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let flags = ["--codex", codex.to_str().unwrap(), "--provider-network"];
    let (mut ui, tap) = tapped(Server::with(&flags));
    ui.call(
        "account.save",
        json!({"requestId": "a", "name": "Metered", "agent": "codex", "auth": "apiKey",
            "credential": "sk-test-not-real"}),
    );
    ui.act(|app| app.refresh(&Hint::Everything));
    ready(&mut ui);
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    choose(&mut ui, "Agent", "Codex");
    choose(&mut ui, "Account", "Metered");
    ui.fill("Message", "hello");
    tap.set("thread.start", Act::LoseReply);
    ui.press("button", "Start");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    ui.press("button", "Retry same request");
    opened(&mut ui);
    ui.act(|app| app.go(Route::New));
    ui.fill("Message", "another");
    ui.until_says("Choose an account for Codex.");
    assert!(!ui.tree().contains("billed separately."));
}

/// The box holds words for another project by the time a message is confirmed.
#[test]
fn words_for_another_project_stay_out_of_the_conversation() {
    let (mut ui, tap) = tapped(Server::start());
    projects(&mut ui, &["shop", "diary"]);
    choose(&mut ui, "Project", "shop");
    ui.fill("Message", "hello");
    tap.set("thread.start", Act::HoldReply);
    ui.key(Key::Enter);
    wait("the start", || threads(&ui).len() == 1);
    again(&mut ui, &tap);
    ui.until("the projects", |app| app.shared.projects.len() == 2);
    choose(&mut ui, "Project", "diary");
    ui.fill("Message", "Private note for my dia");
    ui.rt().focus_by_role("textbox", "Message");
    ui.settle();
    tap.pass();
    heard(&mut ui, "Confirmed: ");
    typed(&mut ui, "ry");
    assert!(ui.app().route == Route::New);
    assert_eq!(new_words(ui.app()), "Private note for my diary");
}

/// What is written after a message that came back is a message of its own.
#[test]
fn words_after_a_returned_message_stay_apart() {
    let (mut ui, tap) = tapped(Server::start());
    let id = finished(&mut ui);
    ui.fill("Message", "Delete the old invoices");
    tap.set("turn.start", Act::LoseReply);
    ui.key(Key::Enter);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    typed(&mut ui, "Thanks");
    assert_eq!(words(ui.app(), &id), "Delete the old invoices\n\nThanks");
    tap.pass();
    ui.press("button", "Retry same request");
    ui.until("the confirmation", |app| app.unresolved.is_empty());
    assert_eq!(words(ui.app(), &id), "Thanks");
}

/// The refusal comes while another server is connected, so the draft it's
/// about isn't there to hear it.
#[test]
fn a_message_refused_under_another_server_can_be_sent_again() {
    let (mut ui, tap) = tapped(Server::start());
    let id = finished(&mut ui);
    ui.fill("Message", "again");
    tap.set("turn.start", Act::HoldReply);
    // Someone else was first.
    ui.call(
        "turn.start",
        json!({"requestId": "x", "threadId": id, "prompt": "first"}),
    );
    idle(&ui);
    ui.key(Key::Enter);
    std::thread::sleep(Duration::from_millis(500));
    elsewhere(&mut ui);
    tap.pass();
    heard(&mut ui, ": ");
    again(&mut ui, &tap);
    let open = id.clone();
    ui.act(move |app| app.open_thread(open));
    ui.until_shown("button", "Copy answer");
    assert!(ui.app().unresolved.is_empty());
    assert!(!ui.tree().contains("may already have been sent"));
    assert_eq!(words(ui.app(), &id), "again");
}

/// A token that someone copied was seen, whatever happens to its dialog.
#[test]
fn a_copied_token_never_comes_back() {
    for button in ["Copy token", "Show"] {
        let (mut ui, tap) = tapped(Server::start());
        issue(&mut ui);
        ui.press("button", "Issue token");
        ui.press("button", button);
        assert!(shown_client(ui.app()).is_some());
        assert!(ui.app().unresolved.is_empty());
        again(&mut ui, &tap);
        assert!(ui.app().unresolved.is_empty());
        assert!(!ui.tree().contains("Not shown yet"));
    }
}

/// Why a token wasn't issued is said even while an older one waits.
#[test]
fn a_refused_token_is_said_beside_a_waiting_one() {
    let (mut ui, tap) = tapped(Server::start());
    let project = projects(&mut ui, &["shop"]).remove(0);
    issue(&mut ui);
    tap.set("client.issue", Act::LoseReply);
    ui.press("button", "Issue token");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    ui.press("checkbox", "Read files");
    choose(&mut ui, "Project", "shop");
    tap.set("project.list", Act::HoldReply);
    // It isn't trusted any more, which the app doesn't know yet.
    let path = ui.app().shared.projects[0].path.clone();
    ui.call(
        "project.bind",
        json!({"requestId": fresh_id(), "projectId": project, "path": path, "trusted": false}),
    );
    ui.press("button", "Issue token");
    let refused = |app: &App| {
        let mut log = app.api.as_ref().unwrap().log().into_iter();
        let last = log.rfind(|call| call.method == "client.issue");
        last.and_then(|call| call.failure)
            .map(|why| why.to_string())
    };
    ui.until("the refusal", move |app| {
        refused(app).is_some_and(|why| !why.is_empty()) && app.unresolved.len() == 1
    });
    let why = refused(ui.app()).unwrap();
    ui.until_says(&why);
    assert!(ui.shows("button", "Get that token"));
    tap.pass();
}

/// A change to a waiting prompt is refused after its conversation closed.
#[test]
fn a_refused_queue_change_is_said_elsewhere() {
    let (mut ui, tap) = tapped(Server::start());
    let other = finished(&mut ui);
    ui.act(|app| app.go(Route::New));
    ui.fill("Message", "wait");
    ui.key(Key::Enter);
    let was = other.clone();
    ui.until("the conversation", move |app| {
        app.thread_id().is_some_and(|id| id != was)
    });
    let id = ui.app().thread_id().unwrap().to_owned();
    ui.until_shown("button", "Add to queue");
    ui.fill("Message", "Delete the build folder");
    ui.press("button", "Add to queue");
    ui.press("button", "Remove prompt 1");
    tap.set("queue.remove", Act::HoldRequest);
    ui.press("button", "Remove");
    // Another window removes it first.
    let queue = ui.call("queue.list", json!({"threadId": id}));
    ui.call(
        "queue.remove",
        json!({"requestId": "r", "threadId": id, "queueId": queue["items"][0]["queueId"]}),
    );
    ui.act(move |app| app.open_thread(other));
    ui.act(|app| app.notices.clear());
    tap.pass();
    heard(&mut ui, "Remove");
}

/// So is an answer to an approval that ended.
#[test]
fn a_refused_answer_is_said_elsewhere() {
    let (mut ui, tap) = tapped(Server::start());
    let other = finished(&mut ui);
    ui.act(|app| app.go(Route::New));
    ui.fill("Message", "ask");
    ui.key(Key::Enter);
    let was = other.clone();
    ui.until("the conversation", move |app| {
        app.thread_id().is_some_and(|id| id != was)
    });
    let id = ui.app().thread_id().unwrap().to_owned();
    ui.until_shown("button", "Allow once");
    std::thread::sleep(Duration::from_millis(900));
    ui.settle();
    tap.set("approval.respond", Act::HoldRequest);
    ui.press("button", "Allow once");
    let turn = ui.call("thread.read", json!({"threadId": id}))["thread"]["turnId"].clone();
    ui.call(
        "turn.cancel",
        json!({"requestId": "c", "threadId": id, "turnId": turn}),
    );
    ui.act(move |app| app.open_thread(other));
    ui.act(|app| app.notices.clear());
    tap.pass();
    heard(&mut ui, "Your answer wasn’t used");
}

/// Focus goes on from the dialog, and nothing covers its buttons.
#[test]
fn a_token_dialog_gives_focus_back() {
    for (copied, next) in [(false, "Get that token"), (true, "Issue token")] {
        let (mut ui, tap) = tapped(Server::start());
        ui.resize(760.0, 480.0);
        issue(&mut ui);
        tap.set("client.issue", Act::LoseReply);
        ui.press("button", "Issue token");
        ui.until("the loss", |app| app.unresolved.len() == 1);
        tap.pass();
        ui.space("button", "Get that token");
        ui.until("the token", |app| shown_client(app).is_some());
        assert!(ui.app().notices.is_empty());
        if copied {
            ui.space("button", "Copy token");
        }
        ui.key(Key::Escape);
        ui.until_focused(next);
        assert!(ui.in_sight() > 0.9);
    }
}

/// A form opens with its first field in sight.
#[test]
fn forms_open_where_they_can_be_seen() {
    let (mut ui, _tap) = tapped(Server::start());
    projects(&mut ui, &["shop"]);
    ui.call("task.configure", json!({"requestId": "t", "enabled": true}));
    ui.resize(760.0, 480.0);
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    ui.leads("New task", "Prompt");
    ui.hold();
    assert!(ui.in_sight() > 0.9, "{}", ui.in_sight());
    ui.act(|app| app.go(Route::Settings(Section::Tools)));
    choose(&mut ui, "Project", "shop");
    ui.leads("Add connection", "Program");
    ui.hold();
    assert!(ui.in_sight() > 0.9, "{}", ui.in_sight());
}

/// A server started offline refuses before it asks the other device, which
/// holds the answer.
#[test]
fn a_retry_offline_never_settles_work_on_another_device() {
    let host = Server::start();
    let (mut ui, tap) = tapped(Server::start());
    let (there, _) = ui.pair(&host, "website");
    ready(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.until_shown("combobox", "Runs on");
    let name: String = there.chars().take(8).collect();
    choose(&mut ui, "Runs on", &format!("Device {name}"));
    ui.fill("Message", "Delete the old invoices");
    tap.set("remote.thread.start", Act::LoseReply);
    ui.press("button", "Start");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    tap.pass();
    let made = |ui: &Ui| {
        let list = ui.tokio.block_on(host.call("thread.list", json!({})));
        list["threads"].as_array().unwrap().len()
    };
    assert_eq!(made(&ui), 1);
    for (flags, open) in [(&["--offline"][..], 1), (&[][..], 0)] {
        ui.server.reopen(flags);
        let api = ui.tokio.block_on(ui.server.owner()).unwrap();
        ui.act(move |app| app.connected(api));
        ui.until("the stream", |app| app.live);
        ready(&mut ui);
        ui.settle();
        let start = std::time::Instant::now();
        // The devices find each other again a moment after a restart.
        while ui.app().unresolved.len() == 1 && start.elapsed() < Duration::from_secs(10) {
            retry(&mut ui, 0);
            ui.until("an answer", |app| {
                app.unresolved.first().is_none_or(|entry| !entry.retrying)
            });
            if open == 1 {
                break;
            }
        }
        assert_eq!(ui.app().unresolved.len(), open, "{:?}", labels(&mut ui));
    }
    assert_eq!(made(&ui), 1, "it ran twice");
}

#[test]
fn settling_one_action_keeps_the_doubt_about_another() {
    let (mut ui, tap) = tapped(Server::start());
    ui.call(
        "account.save",
        json!({"requestId": "a", "accountId": null, "name": "Work", "agent": "codex",
            "auth": "apiKey", "credential": "sk-first"}),
    );
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    ui.act(|app| app.go(Route::Settings(Section::Accounts)));
    tap.set("account.save", Act::LoseRequest);
    ui.press("button", "Remove key for Work");
    ui.press("button", "Remove key");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    ui.settle();
    let doubts = |ui: &mut Ui| ui.tree().matches("didn’t confirm this").count();
    let before = doubts(&mut ui);
    tap.set("preferences.set", Act::LoseReply);
    ui.act(|app| {
        let input = json!({"requestId": fresh_id(), "key": "theme", "value": "dark"});
        let input = serde_json::from_value(input).unwrap();
        app.send(methods::PREFERENCES_SET, input, None, "Theme", |_, _| {});
    });
    ui.until("the loss", |app| app.unresolved.len() == 2);
    tap.pass();
    retry(&mut ui, 1);
    ui.until("the answer", |app| app.unresolved.len() == 1);
    ui.settle();
    assert_eq!(doubts(&mut ui), before);
    // Checking it says it for the card too.
    ui.press("button", "I checked it");
    ui.settle();
    assert_eq!(doubts(&mut ui), 0);
}
