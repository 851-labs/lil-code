//! Drive the composer against real servers by pressing its controls.

use super::*;
use crate::testing::Ui;
use lil_rune_core::{
    Api, connect_direct,
    protocol::{
        Access,
        methods::{ACCOUNT_LIST, AGENT_LIST, PREFERENCES_READ, PROJECT_LIST},
    },
    testing::{LossyProxy, Server},
};
use rune::{ClipboardContent, ClipboardImage, Ime, Key, KeyEvent, Mods};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::PathBuf, sync::Arc, time::Duration};

/// Load the lists that other features own.
fn lists(ui: &mut Ui) {
    ui.act(|app| {
        // Start empty, so waiting below can't accept an earlier answer.
        app.shared.agents.clear();
        app.shared.projects.clear();
        app.shared.accounts.clear();
        app.shared.preferences = None;
        app.read(AGENT_LIST, EMPTY, None, |app, list| {
            app.shared.agents = list.map(|list| list.agents).unwrap_or_default();
        });
    });
    ui.until("agents", |app| !app.shared.agents.is_empty());
    // One after another, so the last answer means they've all arrived.
    ui.act(|app| {
        app.read(PROJECT_LIST, EMPTY, None, |app, list| {
            app.shared.projects = list.map(|list| list.projects).unwrap_or_default();
            app.read(ACCOUNT_LIST, EMPTY, None, |app, list| {
                app.shared.accounts = list.map(|list| list.accounts).unwrap_or_default();
                app.read(PREFERENCES_READ, EMPTY, None, |app, found| {
                    app.shared.preferences = found.ok();
                });
            });
        });
    });
    ui.until("preferences", |app| app.shared.preferences.is_some());
}

fn start() -> Ui {
    let mut ui = Ui::start();
    lists(&mut ui);
    ui.until_shown("textbox", "Message");
    ui
}

/// Choose from a menu by its label and an option's name.
#[track_caller]
fn choose(ui: &mut Ui, menu: &str, option: &str) {
    ui.press("combobox", menu);
    ui.press("option", option);
}

fn enter(ui: &mut Ui, mods: Mods) {
    ui.rt().key(KeyEvent {
        key: Key::Enter,
        mods,
    });
    ui.settle();
}

fn draft(app: &App, place: &Place) -> drafts::Draft {
    app.features
        .composer
        .drafts
        .get(place)
        .cloned()
        .unwrap_or_default()
}

fn words(ui: &mut Ui) -> String {
    let place = ui
        .app()
        .thread_id()
        .map_or(Place::New, |id| Place::Thread(id.to_owned()));
    draft(ui.app(), &place).edit.text.clone()
}

/// Start a conversation from the page and wait for it to open.
#[track_caller]
fn converse(ui: &mut Ui, prompt: &str) -> String {
    ui.act(|app| app.go(Route::New));
    ui.fill("Message", prompt);
    ui.press("button", "Start");
    opened_thread(ui)
}

#[track_caller]
fn opened_thread(ui: &mut Ui) -> String {
    ui.until("the conversation", |app| {
        app.features.composer.open.head.is_some()
    });
    ui.app().thread_id().unwrap().to_owned()
}

fn read(ui: &Ui, thread: &str) -> Value {
    ui.call("thread.read", json!({"threadId": thread}))
}

/// Wait on the server, not the window.
#[track_caller]
fn server_until(ui: &Ui, thread: &str, status: &str) -> Value {
    for _ in 0..400 {
        let found = read(ui, thread);
        if found["thread"]["status"] == status {
            return found;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("never {status}: {}", read(ui, thread));
}

#[track_caller]
fn until_status(ui: &mut Ui, status: &str) {
    let status: lil_rune_core::protocol::Status = serde_json::from_value(json!(status)).unwrap();
    ui.until("a status", move |app| {
        head(app).is_some_and(|head| head.status.known() == Some(status))
    });
}

/// Someone else replies, and Send is pressed before the window has heard.
#[track_caller]
fn overtake(ui: &mut Ui, thread: &str) {
    until_status(ui, "completed");
    let before = head(ui.app()).cloned();
    ui.call(
        "turn.start",
        json!({"requestId":"other","threadId":thread,"prompt":"theirs"}),
    );
    server_until(ui, thread, "completed");
    // Take in the live update first, so it can't arrive during the press.
    let old = before.as_ref().map(|head| head.turn_id.clone());
    ui.until("their turn", move |app| {
        head(app).is_some_and(|head| {
            Some(&head.turn_id) != old.as_ref()
                && head.status.known() == Some(lil_rune_core::protocol::Status::Completed)
        })
    });
    // Press before anything else is polled, or a late reload could catch up.
    ui.rt()
        .update(|app, _| app.features.composer.open.head = before);
    ui.rt().click_by_role("button", "Send");
    ui.settle();
}

fn calls(ui: &mut Ui, method: &str) -> usize {
    let log = ui.app().api.as_ref().unwrap().log();
    log.iter().filter(|call| call.method == method).count()
}

/// The user's prompts in order, as the server has them.
fn prompts(found: &Value) -> Vec<String> {
    found["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["role"] == "user")
        .map(|item| item["text"].as_str().unwrap().to_owned())
        .collect()
}

fn resize(ui: &mut Ui, width: f32, height: f32) {
    ui.rt().set_viewport((width, height), 2.0);
    ui.settle();
}

/// The smallest window.
fn small(ui: &mut Ui) {
    resize(ui, 760.0, 480.0);
}

fn png(side: u32, fill: u8) -> Vec<u8> {
    rune::encode_png_rgba8(side, side, &vec![fill; (side * side * 4) as usize]).unwrap()
}

/// Quit and launch the app again with the same private data.
fn relaunch(ui: &mut Ui, api: impl FnOnce(&mut Ui) -> Arc<Api>) {
    let (handle, data) = (ui.tokio.handle().clone(), ui.app().data.clone());
    ui.act(move |app| {
        let secrets = Arc::new(lil_rune_core::MemorySecrets::default());
        *app = App::with_handle(handle, data, secrets);
    });
    let api = api(ui);
    ui.act(move |app| app.connected(api));
    ui.until("the refresh stream", |app| app.live);
}

fn owner(ui: &mut Ui) -> Arc<Api> {
    ui.tokio.block_on(ui.server.owner()).unwrap()
}

#[test]
fn return_starts_a_conversation_with_no_access() {
    let mut ui = start();
    ui.snap("composer-new");
    ui.audit();
    ui.fill("Message", "first line");
    enter(&mut ui, Mods::SHIFT);
    ui.rt().paste("second");
    ui.settle();
    assert_eq!(words(&mut ui), "first line\nsecond");
    assert!(!ui.sent("thread.start"));

    // Return belongs to the input method until it commits.
    ui.rt().ime(Ime::Preedit("に".into(), None, vec![]));
    enter(&mut ui, Mods::default());
    assert!(calls(&mut ui, "thread.start") == 0);
    ui.rt().ime(Ime::Commit("日".into()));
    ui.settle();
    enter(&mut ui, Mods::default());
    let id = opened_thread(&mut ui);
    assert!(ui.sent("thread.start"));
    let found = server_until(&ui, &id, "completed");
    assert_eq!(prompts(&found), ["first line\nsecond日"]);
    assert_eq!(found["thread"]["access"], "none");
    assert_eq!(found["thread"]["agent"], "fake");
    assert!(draft(ui.app(), &Place::New).is_empty());
}

#[test]
fn access_is_explained_and_another_project_returns_it_to_none() {
    let mut ui = start();
    let website = ui.project("website");
    ui.project("mobile-app");
    lists(&mut ui);
    assert!(!ui.shows("radio", "Read only"));
    choose(&mut ui, "Project", "website");
    ui.fill("Message", "tidy the readme");
    ui.press("radio", "Edit and run");
    ui.until_shown("button", "Start with edit access");
    assert!(
        ui.tree()
            .contains("Each edit and command waits for your approval.")
    );
    ui.snap("composer-new-edit");
    ui.audit();
    small(&mut ui);
    ui.snap("composer-new-small");
    ui.audit();
    resize(&mut ui, 1240.0, 800.0);

    choose(&mut ui, "Project", "mobile-app");
    assert_eq!(draft(ui.app(), &Place::New).access, Access::None);
    ui.until_shown("button", "Start");
    choose(&mut ui, "Project", "website");
    ui.press("radio", "Read only");
    choose(&mut ui, "Location", "New worktree");
    ui.fill("Start from", "main");
    ui.press("button", "Start");
    let id = opened_thread(&mut ui);
    let thread = &server_until(&ui, &id, "completed")["thread"];
    assert_eq!(thread["access"], "read");
    assert_eq!(thread["projectId"], website);
    assert_eq!(
        thread["location"],
        json!({"kind":"newWorktree","base":"main"})
    );
    // Access isn't carried into the next conversation.
    assert_eq!(draft(ui.app(), &Place::New).access, Access::None);
}

#[test]
fn only_an_agents_own_accounts_are_offered() {
    let mut ui = start();
    for (name, agent) in [("Work", "codex"), ("Home", "codex"), ("Studio", "claude")] {
        ui.call(
            "account.save",
            json!({"requestId": name, "name": name, "agent": agent, "auth": "subscription"}),
        );
    }
    lists(&mut ui);
    ui.hold();
    ui.act(|app| {
        // Agents that aren't installed on this machine can't be chosen.
        for agent in &mut app.shared.agents {
            agent.available = true;
        }
    });
    ui.fill("Message", "hello");
    assert!(!ui.shows("combobox", "Account"));
    choose(&mut ui, "Agent", "Codex");
    ui.press("combobox", "Account");
    ui.until_shown("option", "Work");
    assert!(ui.shows("option", "Home") && !ui.shows("option", "Studio"));
    ui.rt().key(KeyEvent {
        key: Key::Escape,
        mods: Mods::default(),
    });
    ui.settle();
    assert!(ui.tree().contains("Choose an account for Codex."));
    enter(&mut ui, Mods::default());
    assert_eq!(calls(&mut ui, "thread.start"), 0);
    choose(&mut ui, "Account", "Work");
    choose(&mut ui, "Effort", "Extra high");
    ui.snap("composer-new-account");
    ui.audit();
    let shown = draft(ui.app(), &Place::New);
    assert!(shown.start.account.is_some() && shown.start.effort.is_some());
    // The other agent has one account, so it needs no choice.
    choose(&mut ui, "Agent", "Claude Code");
    assert!(!ui.tree().contains("Choose an account"));
}

#[test]
fn a_reply_answers_the_turn_on_screen() {
    let mut ui = start();
    let id = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.snap("composer-reply");
    ui.audit();
    ui.fill("Message", "my reply");
    // Someone else replies. The window hasn't heard yet when Send is pressed.
    overtake(&mut ui, &id);
    ui.until("the refusal", |app| {
        draft(app, &Place::Thread(app.thread_id().unwrap().into()))
            .failure
            .is_some_and(|failure| failure.is("stale_turn"))
    });
    assert_eq!(words(&mut ui), "my reply");
    assert!(ui.tree().contains("The conversation moved on"));
    until_status(&mut ui, "completed");
    ui.snap("composer-stale");
    ui.audit();
    // Nothing resends by itself. A person's next press uses the new head.
    assert_eq!(calls(&mut ui, "turn.start"), 1);
    ui.press("button", "Send");
    ui.until("the reply", |app| {
        draft(app, &Place::Thread(app.thread_id().unwrap().into())).is_empty()
    });
    let found = server_until(&ui, &id, "completed");
    assert_eq!(prompts(&found), ["hello", "theirs", "my reply"]);
    assert!(ui.sent("turn.start"));
}

#[test]
fn a_reply_always_names_its_access() {
    let mut ui = start();
    ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    ui.press("radio", "Read only");
    let id = {
        ui.fill("Message", "look around");
        ui.press("button", "Start");
        opened_thread(&mut ui)
    };
    until_status(&mut ui, "completed");
    ui.fill("Message", "again");
    // A blank reply starts at none and says what that changes.
    assert!(ui.tree().contains("the agent starts a fresh session"));
    choose(&mut ui, "Access", "Edit and run");
    ui.snap("composer-reply-edit");
    ui.audit();
    small(&mut ui);
    ui.snap("composer-reply-small");
    ui.press("button", "Send");
    ui.until("the reply", |app| {
        head(app).is_some_and(|head| head.access.known() == Some(Access::Edit))
    });
    until_status(&mut ui, "completed");
    ui.fill("Message", "once more");
    ui.press("button", "Send");
    ui.until("access returned to none", |app| {
        head(app).is_some_and(|head| head.access.known() == Some(Access::None))
    });
    assert_eq!(prompts(&server_until(&ui, &id, "completed")).len(), 3);
}

#[test]
fn a_running_turn_takes_a_steer() {
    let mut ui = start();
    let id = converse(&mut ui, "wait");
    ui.until_shown("button", "Steer");
    assert!(ui.shows("button", "Add to queue"));
    ui.fill("Message", "go left");
    ui.snap("composer-steer");
    ui.audit();
    enter(&mut ui, Mods::default());
    ui.until("the steer", |app| {
        draft(app, &Place::Thread(app.thread_id().unwrap().into())).is_empty()
    });
    let found = server_until(&ui, &id, "completed");
    assert!(found.to_string().contains("go left"), "{found}");
    assert!(ui.sent("turn.steer") && ui.sent("queue.list"));
    ui.until("delivery", |app| {
        let queue = &app.features.composer.open.queue;
        queue.steered.is_none() && queue.view.is_some()
    });
}

#[test]
fn queued_prompts_can_be_edited_moved_removed_and_resumed() {
    let mut ui = start();
    // A question holds the turn open. It can't be steered.
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    assert!(!ui.shows("button", "Steer"));
    for prompt in ["one", "two", "three"] {
        ui.fill("Message", prompt);
        enter(&mut ui, Mods::default());
        ui.until_shown(
            "button",
            &format!(
                "Remove prompt {}",
                match prompt {
                    "one" => 1,
                    "two" => 2,
                    _ => 3,
                }
            ),
        );
    }
    let queue = |ui: &Ui| -> Vec<String> {
        ui.call("queue.list", json!({"threadId": id}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["prompt"].as_str().unwrap().to_owned())
            .collect()
    };
    let until =
        |ui: &mut Ui, expected: &[&str]| {
            let expected: Vec<String> = expected.iter().map(|&word| word.to_owned()).collect();
            let wanted = expected.clone();
            ui.until("the queue", move |app| {
                let state = &app.features.composer.open.queue;
                state.view.as_ref().is_some_and(|view| {
                    view.items.iter().map(|item| &item.prompt).eq(wanted.iter())
                }) && !state.is_busy()
            });
            assert_eq!(queue(ui), expected);
        };
    ui.snap("composer-queue");
    ui.audit();
    ui.press("button", "Move prompt 3 up");
    until(&mut ui, &["one", "three", "two"]);
    ui.press("button", "Edit prompt 2");
    ui.fill("Queued prompt", " times");
    ui.snap("composer-queue-edit");
    ui.audit();
    small(&mut ui);
    ui.snap("composer-queue-small");
    resize(&mut ui, 1240.0, 800.0);
    ui.press("button", "Save");
    until(&mut ui, &["one", "three times", "two"]);
    ui.press("button", "Remove prompt 1");
    // Nothing leaves the queue before the person confirms.
    assert_eq!(calls(&mut ui, "queue.remove"), 0);
    ui.press("button", "Remove");
    until(&mut ui, &["three times", "two"]);

    let turn = read(&ui, &id)["thread"]["turnId"].clone();
    ui.call(
        "turn.cancel",
        json!({"requestId":"stop","threadId":id,"turnId":turn}),
    );
    ui.until_shown("button", "Resume queue");
    until_status(&mut ui, "cancelled");
    assert!(ui.tree().contains("The last turn was stopped."));
    ui.fill("Message", "too soon");
    assert!(
        ui.tree()
            .contains("Resume or remove the waiting prompts before you reply.")
    );
    ui.snap("composer-queue-paused");
    ui.audit();
    ui.press("button", "Resume queue");
    ui.until("the queue to drain", |app| {
        app.features.composer.open.queue.waiting() == 0
    });
    let found = server_until(&ui, &id, "completed");
    assert_eq!(prompts(&found), ["question", "three times", "two"]);
    for method in ["add", "list", "update", "remove", "resume"] {
        assert!(ui.sent(&format!("queue.{method}")), "queue.{method}");
    }
}

#[test]
fn files_are_checked_uploaded_once_and_sent() {
    let mut ui = start();
    ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    let dir = ui.server.dir.path().join("picked");
    std::fs::create_dir(&dir).unwrap();
    let file = |name: &str, data: &[u8]| -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, data).unwrap();
        path
    };
    let count = |app: &App| draft(app, &Place::New).files.len();

    // Pick one good file, one that's too big and a folder.
    let notes = file("notes.txt", b"remember the milk");
    let big = file("big.log", &vec![b'a'; 65 << 10]);
    ui.press("button", "Attach files");
    ui.rt()
        .resolve_file_dialog_files(Some(vec![notes, big, dir.clone()]))
        .unwrap();
    ui.until("the good file", |app| count(app) == 1);
    let tree = ui.tree();
    assert!(tree.contains("“big.log” is 65 KB. Text files can be up to 64 KB."));
    assert!(tree.contains("“picked” is a folder."));
    assert!(tree.contains("Everyone with access to this conversation can see these files"));
    ui.snap("composer-files");
    ui.audit();

    // Paste a picture, then drop too many.
    ui.rt().focus_by_role("textbox", "Message");
    let image = ClipboardImage::from_png(png(8, 1)).unwrap();
    ui.rt()
        .paste_content(ClipboardContent::default().with_image(image));
    ui.until("the picture", |app| count(app) == 2);
    let (x, y) = ui.rt().find("composer-box").unwrap();
    let drops = [1, 2, 3].map(|n| file(&format!("{n}.txt"), &[b'0' + n]));
    ui.rt().drop_files(drops.to_vec(), Some((x, y)));
    ui.until("the dropped files", |app| count(app) == 4);
    assert!(ui.tree().contains("A message can carry 4 files."));

    // The test agent can't read pictures.
    ui.fill("Message", "read these");
    assert!(ui.tree().contains("Images need Codex."));
    ui.press("button", "Remove Pasted image.png");
    assert_eq!(calls(&mut ui, "attachment.upload"), 0);
    ui.press("button", "Start");
    let id = opened_thread(&mut ui);
    let found = server_until(&ui, &id, "completed");
    let sent = found["items"][0]["attachments"].as_array().unwrap();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0]["name"], "notes.txt");
    assert_eq!(calls(&mut ui, "attachment.upload"), 3);
}

#[test]
fn sending_again_never_uploads_again() {
    let mut ui = start();
    let project = ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    ui.fill("Message", "hello");
    ui.press("button", "Start");
    let id = opened_thread(&mut ui);
    until_status(&mut ui, "completed");
    ui.fill("Message", "with a file");
    let place = Place::Thread(id.clone());
    ui.act(|app| {
        send::take(app, &place, vec![files::File::new("a.txt", b"a".into())]);
    });
    overtake(&mut ui, &id);
    ui.until("the refusal", |app| draft(app, &place).failure.is_some());
    let kept = draft(ui.app(), &place);
    assert!(kept.files[0].uploaded_to(&project).is_some());
    until_status(&mut ui, "completed");
    ui.press("button", "Send");
    ui.until("the reply", |app| draft(app, &place).is_empty());
    assert_eq!(calls(&mut ui, "attachment.upload"), 1);
    let found = server_until(&ui, &id, "completed");
    let last = found["items"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|item| item["role"] == "user")
        .unwrap();
    assert_eq!(last["attachments"][0]["name"], "a.txt");
}

/// A window whose server's replies can be lost.
fn lossy() -> (Ui, LossyProxy, tokio::runtime::Runtime) {
    let net = tokio::runtime::Runtime::new().unwrap();
    let server = Server::start();
    let proxy = net.block_on(LossyProxy::start(&server));
    let url = proxy.url.clone();
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move {
            let token = server.token.clone().into();
            connect_direct(&url, token, None, Some(server.dir.path())).await
        })
    });
    lists(&mut ui);
    ui.until_shown("textbox", "Message");
    (ui, proxy, net)
}

#[test]
fn a_lost_reply_keeps_the_draft_through_a_relaunch() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "only once");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    assert_eq!(words(&mut ui), "only once");
    assert!(ui.app().route == Route::New);
    ui.snap("composer-unconfirmed");
    ui.audit();
    // Sending again asks first, because it could do the work twice.
    ui.press("button", "Start");
    ui.until_shown("button", "Send again");
    ui.press("button", "Cancel");
    assert_eq!(calls(&mut ui, "thread.start"), 1);

    let data = ui.app().data.clone();
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    proxy.lose_replies(false);
    relaunch(&mut ui, owner);
    lists(&mut ui);
    ui.until_shown("textbox", "Message");
    assert_eq!(words(&mut ui), "only once");
    assert!(ui.tree().contains("This may already have been sent"));
    ui.snap("composer-restored");
    let path = drafts::path(&data, &device);
    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));

    // Confirming the saved request clears the draft without a second send,
    // and opens the conversation it began.
    ui.press("button", "Retry same request");
    ui.until("the confirmation", |app| draft(app, &Place::New).is_empty());
    assert!(draft(ui.app(), &Place::New).pending.is_none());
    let list = ui.call("thread.list", json!({}));
    assert_eq!(list["threads"].as_array().unwrap().len(), 1);
    let made = list["threads"][0]["threadId"].as_str().unwrap();
    ui.until("the conversation", |app| app.thread_id().is_some());
    assert_eq!(ui.app().thread_id(), Some(made));
}

#[test]
fn a_dismissed_send_leaves_the_draft() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "keep me");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    proxy.lose_replies(false);
    ui.press("button", "I checked it");
    ui.act(|app| app.refresh(&Hint::Everything));
    assert_eq!(words(&mut ui), "keep me");
    assert!(draft(ui.app(), &Place::New).pending.is_none());
}

#[test]
fn a_lost_upload_is_settled_by_the_next_one() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    ui.fill("Message", "with a file");
    ui.act(|app| {
        send::take(
            app,
            &Place::New,
            vec![files::File::new("a.txt", b"a".into())],
        )
    });
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the lost upload", |app| !app.unresolved.is_empty());
    assert!(ui.tree().contains("“a.txt” wasn’t uploaded"));
    assert_eq!(calls(&mut ui, "thread.start"), 0);
    ui.snap("composer-upload-failed");
    ui.audit();
    proxy.lose_replies(false);
    ui.press("button", "Start");
    opened_thread(&mut ui);
    assert!(ui.app().unresolved.is_empty());
}

#[test]
fn drafts_stay_with_their_server() {
    let mut ui = start();
    ui.fill("Message", "for the first server");
    ui.act(App::disconnect);
    let again = owner(&mut ui);
    ui.act(move |app| app.connected(again));
    ui.until("the draft", |app| drafts::current(app).is_some());
    assert_eq!(words(&mut ui), "for the first server");

    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    // The old draft isn't shown even for the moment before the new one loads.
    assert!(!ui.tree().contains("for the first server"));
    ui.until("the other server’s draft", |app| {
        drafts::current(app).is_some()
    });
    assert_eq!(words(&mut ui), "");
    ui.fill("Message", "for the second");

    let back = owner(&mut ui);
    ui.act(move |app| app.connected(back));
    ui.until("the draft", |app| drafts::current(app).is_some());
    assert_eq!(words(&mut ui), "for the first server");
}

#[test]
fn a_conversations_draft_survives_leaving_and_quitting() {
    let mut ui = start();
    let first = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.fill("Message", "half a thought");
    let second = converse(&mut ui, "another");
    assert_eq!(words(&mut ui), "");
    let thread = first.clone();
    ui.act(move |app| app.open_thread(thread));
    assert_eq!(words(&mut ui), "half a thought");
    relaunch(&mut ui, owner);
    ui.act(move |app| app.open_thread(first));
    ui.until("the draft", |app| drafts::current(app).is_some());
    assert_eq!(words(&mut ui), "half a thought");
    ui.act(move |app| app.open_thread(second));
    assert_eq!(words(&mut ui), "");
}

#[test]
fn a_damaged_draft_file_is_set_aside() {
    let mut ui = start();
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    let path = drafts::path(&ui.app().data.clone(), &device);
    ui.fill("Message", "x");
    ui.until("the file", |_| path.exists());
    relaunch(&mut ui, |ui| {
        std::fs::write(&path, "{not json").unwrap();
        owner(ui)
    });
    ui.until("the notice", |app| {
        app.notices.iter().any(|n| n.text.contains("damaged"))
    });
    assert!(path.with_extension("damaged").exists());
    ui.until_shown("textbox", "Message");
}

#[test]
fn a_narrow_connection_keeps_access_and_its_own_prompts() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let project = net.block_on(server.project("website"));
    let begin = json!({"requestId":"begin","agent":"fake","projectId":project,"access":"read","prompt":"question"});
    let id = net.block_on(server.call("thread.start", begin))["threadId"]
        .as_str()
        .unwrap()
        .to_owned();
    let scope = project.clone();
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { server.scoped(&["read", "run"], Some(&scope)).await })
    });
    let thread = id.clone();
    ui.act(move |app| app.open_thread(thread));
    until_status(&mut ui, "waiting");
    let turn = read(&ui, &id)["thread"]["turnId"].clone();
    ui.call(
        "queue.add",
        json!({"requestId":"q","threadId":id,"turnId":turn,"prompt":"the owner’s"}),
    );
    ui.until_shown("button", "Remove prompt 1");
    ui.fill("Message", "mine");
    ui.press("button", "Add to queue");
    ui.until_shown("button", "Remove prompt 2");
    ui.snap("composer-narrow");
    ui.audit();
    // Only the prompt sent from here can be changed.
    ui.rt().click_by_role("button", "Remove prompt 1");
    ui.settle();
    assert!(ui.app().confirm.is_none());
    ui.press("button", "Remove prompt 2");
    ui.press("button", "Remove");
    ui.until("the removal", |app| {
        app.features.composer.open.queue.waiting() == 1
    });
    ui.call(
        "turn.cancel",
        json!({"requestId":"stop","threadId":id,"turnId":turn}),
    );
    until_status(&mut ui, "cancelled");
    let item = ui.call("queue.list", json!({"threadId":id}))["items"][0]["queueId"].clone();
    ui.call(
        "queue.remove",
        json!({"requestId":"gone","threadId":id,"queueId":item}),
    );
    ui.until("an empty queue", |app| {
        app.features.composer.open.queue.waiting() == 0
    });
    assert!(!ui.shows("combobox", "Access"));
    ui.fill("Message", "carry on");
    ui.press("button", "Send");
    ui.until("the reply", |app| {
        draft(app, &Place::Thread(app.thread_id().unwrap().into())).is_empty()
    });
    assert_eq!(
        server_until(&ui, &id, "completed")["thread"]["access"],
        "read"
    );
}

#[test]
fn a_reader_cannot_send() {
    let server = Server::start();
    let mut ui = Ui::with(server, |server| {
        Box::pin(async move { server.scoped(&["read"], None).await })
    });
    lists(&mut ui);
    ui.fill("Message", "hello");
    assert!(
        ui.tree()
            .contains("This connection can’t start conversations here.")
    );
    enter(&mut ui, Mods::default());
    let id = ui.call(
        "thread.start",
        json!({"requestId":"s","agent":"fake","prompt":"hi"}),
    )["threadId"]
        .as_str()
        .unwrap()
        .to_owned();
    ui.act(move |app| app.open_thread(id));
    until_status(&mut ui, "completed");
    assert!(
        ui.tree()
            .contains("can read this conversation but not reply")
    );
    ui.snap("composer-reader");
    ui.audit();
    assert_eq!(
        calls(&mut ui, "thread.start") + calls(&mut ui, "turn.start"),
        0
    );
}

#[test]
fn a_paired_device_runs_replies_and_stops() {
    let host = Server::start();
    let mut ui = start();
    let (there, _) = ui.pair(&host, "website");
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the device", |app| {
        !app.features.composer.devices.is_empty()
    });
    choose(&mut ui, "Project", "website");
    choose(&mut ui, "Runs on", &parts::device_name(&there));
    ui.press("radio", "Read only");
    ui.fill("Message", "wait");
    ui.snap("composer-new-remote");
    ui.audit();
    ui.press("button", "Start");
    ui.until("the conversation", |app| app.thread_id().is_some());
    assert!(ui.sent("remote.thread.start"));
    let id = ui.app().thread_id().unwrap().to_owned();
    ui.until("it to sync", |app| {
        app.features.composer.open.head.is_some()
    });
    until_status(&mut ui, "running");
    let found = ui
        .tokio
        .block_on(host.call("thread.read", json!({"threadId": id})));
    assert_eq!(found["thread"]["ownerId"], there);
    assert_eq!(found["thread"]["access"], "read");
    // Another device's turn can be stopped, not steered or queued behind.
    assert!(!ui.shows("button", "Steer") && !ui.shows("button", "Add to queue"));
    ui.act(|app| app.notices.clear());
    ui.snap("composer-remote");
    ui.audit();
    ui.press("button", "Stop");
    until_status(&mut ui, "cancelled");
    assert!(ui.sent("remote.turn.cancel"));
    ui.fill("Message", "carry on");
    ui.press("button", "Send");
    ui.until("the reply", |app| {
        draft(app, &Place::Thread(app.thread_id().unwrap().into())).is_empty()
    });
    assert!(ui.sent("remote.turn.start"));
    until_status(&mut ui, "completed");
    let found = ui
        .tokio
        .block_on(host.call("thread.read", json!({"threadId": id})));
    assert_eq!(prompts(&found), ["wait", "carry on"]);
    assert_eq!(calls(&mut ui, "queue.list"), 0);
}
