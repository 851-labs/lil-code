//! Drive the composer against real servers by pressing its controls.

use super::*;
use crate::{features::accounts, testing::Ui};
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
            // The app loads this too. Losing this reply must not undo that.
            if let Ok(list) = list {
                app.shared.agents = list.agents;
            }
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
    // Let every read finish, or a late one could catch up before the press.
    ui.hold();
    ui.act(|app| app.features.composer.open.head = before);
    ui.press("button", "Send");
}

/// Wait until the window shows the server's latest turn.
#[track_caller]
fn caught_up(ui: &mut Ui, thread: &str) {
    let turn = read(ui, thread)["thread"]["turnId"].clone();
    ui.until("the latest turn", |app| {
        head(app).is_some_and(|head| turn == head.turn_id.as_str())
    });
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
fn an_account_that_bills_separately_is_never_chosen_for_anyone() {
    let mut ui = start();
    ui.call(
        "account.save",
        json!({"requestId": "a", "name": "Metered", "agent": "codex", "auth": "apiKey"}),
    );
    lists(&mut ui);
    ui.hold();
    let account = ui.app().shared.accounts[0].account_id.clone();
    // Not as the only one that fits, and not as the default.
    for default in [None, Some(account)] {
        ui.act(|app| {
            for agent in &mut app.shared.agents {
                agent.available = true;
            }
            let preferences = app.shared.preferences.as_mut().unwrap();
            preferences.default_account_id = default;
        });
        ui.fill("Message", "hello");
        choose(&mut ui, "Agent", "Codex");
        assert!(ui.tree().contains("Choose an account for Codex."));
        enter(&mut ui, Mods::default());
        assert_eq!(calls(&mut ui, "thread.start"), 0);
    }
    assert!(!ui.tree().contains("billed separately"));
    choose(&mut ui, "Account", "Metered");
    assert!(
        ui.tree()
            .contains("Uses an API key, which is billed separately.")
    );
    assert!(!ui.tree().contains("Choose an account for"));
    ui.snap("composer-new-billed");
    ui.audit();
}

#[test]
fn listed_models_can_be_chosen_and_limit_effort_and_images() {
    let model = |value: Value| serde_json::from_value::<accounts::InspectedModel>(value).unwrap();
    let known = [
        model(json!({"id": "big", "default": true, "inputModalities": ["text", "image"]})),
        model(json!({"id": "small", "inputModalities": ["text"], "reasoningEfforts": ["low"]})),
    ];
    let levels = |id| new::efforts(Some("codex"), &known, id);
    let low = lil_rune_core::protocol::ReasoningEffort::Low;
    assert_eq!(levels(None).len(), 6);
    assert_eq!(levels(Some("typed")).len(), 6);
    assert!(levels(Some("small")) == [low]);
    let mut draft = Draft::default();
    draft.edit.replace_text("look");
    draft
        .files
        .push(files::File::new("a.png", png(8, 1)).unwrap());
    let problem = |model| send::problem(&draft, Some("codex"), model, Some("p"));
    assert!(problem(None).is_none() && problem(Some(&known[0])).is_none());
    assert!(
        problem(Some(&known[1]))
            .unwrap()
            .contains("can’t read images")
    );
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
    caught_up(&mut ui, &id);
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
        let state = &app.features.composer;
        state.drafts.steers.is_empty() && state.open.queue.view.is_some()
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
                }) && !queue::busy(app)
            });
            assert_eq!(queue(ui), expected);
        };
    ui.snap("composer-queue");
    ui.audit();
    ui.press("button", "Move prompt 3 up");
    until(&mut ui, &["one", "three", "two"]);
    ui.press("button", "Edit prompt 2");
    ui.fill("Queued prompt 2", " times");
    ui.snap("composer-queue-edit");
    ui.audit();
    small(&mut ui);
    ui.snap("composer-queue-small");
    resize(&mut ui, 1240.0, 800.0);
    ui.press("button", "Save prompt 2");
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
    assert!(tree.contains("Every paired device gets a copy once they’re uploaded"));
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
    caught_up(&mut ui, &id);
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
fn agents_that_never_loaded_are_not_called_missing() {
    let (mut ui, proxy, _net) = lossy();
    // Forgetting while a read is due would take its late answer as new.
    ui.until("the lists", |app| accounts::known(app) == Some(true));
    proxy.lose_replies(true);
    ui.act(|app| {
        app.features.accounts.forget();
        app.shared.agents.clear();
        app.refresh(&crate::app::Hint::Everything);
    });
    ui.until_says("The list of agents didn’t load.");
    ui.snap("composer-unread");
    proxy.lose_replies(false);
    ui.press("button", "Load agents again");
    ui.until("agents", |app| {
        !app.shared.agents.is_empty() && accounts::known(app) == Some(true)
    });
    assert!(!ui.shows("button", "Load agents again"));
}

#[test]
fn projects_that_never_loaded_are_not_called_missing() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("shop");
    proxy.lose_replies(true);
    ui.act(|app| {
        app.features.sidebar.forget();
        app.shared.projects.clear();
        app.refresh(&crate::app::Hint::Everything);
        app.go(Route::Settings(crate::Section::Tools));
    });
    ui.until_shown("button", "Load projects again");
    assert!(!ui.tree().contains("There are no projects here yet"));
    ui.audit();
    ui.act(|app| app.go(Route::Settings(crate::Section::Import)));
    ui.until_shown("button", "Load projects again");
    assert!(!ui.tree().contains("Add a trusted project first"));
    ui.snap("import-unread");
    proxy.lose_replies(false);
    ui.press("button", "Load projects again");
    ui.until("the project", |app| app.shared.projects.len() == 1);
    assert!(!ui.shows("button", "Load projects again"));
}

#[test]
fn a_chosen_agent_is_never_swapped_for_another() {
    let (mut ui, proxy, _net) = lossy();
    ui.until("the lists", |app| accounts::known(app) == Some(true));
    ui.act(|app| app.features.composer.drafts.new.start.agent = Some("opencode".into()));
    ui.fill("Message", "for OpenCode only");
    ui.until_says("Add a OpenCode account");
    proxy.lose_replies(true);
    ui.act(|app| {
        app.features.accounts.forget();
        app.shared.agents.clear();
        app.refresh(&crate::app::Hint::Everything);
    });
    ui.until_says("The list of agents didn’t load.");
    proxy.lose_replies(false);
    ui.press("button", "Load agents again");
    ui.until("agents", |app| accounts::known(app) == Some(true));
    // One the server doesn't have at all is said, not replaced.
    ui.act(|app| app.shared.agents.retain(|agent| agent.agent != "opencode"));
    ui.until_says("OpenCode isn’t available. Choose another agent.");
    ui.audit();
    // Return is the other way to start.
    ui.rt().focus_by_role("textbox", "Message");
    ui.key(Key::Enter);
    ui.settle();
    assert_eq!(calls(&mut ui, "thread.start"), 0);
}

#[test]
fn a_lost_reply_keeps_the_draft_through_a_relaunch() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "only once");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    assert_eq!(words(&mut ui), "only once\n\n");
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
    assert_eq!(words(&mut ui), "only once\n\n");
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

/// Where a keyed element is drawn.
#[track_caller]
fn bounds(ui: &mut Ui, key: &str) -> [f64; 4] {
    fn search(node: &Value, key: &str) -> Option<[f64; 4]> {
        if node["key"] == key {
            return serde_json::from_value(node["bounds"].clone()).ok();
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|child| search(child, key))
    }
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    search(&tree, key).unwrap_or_else(|| panic!("no {key}: {tree}"))
}

fn reconnect(ui: &mut Ui) {
    let api = owner(ui);
    ui.act(move |app| app.connected(api));
    ui.until("the drafts", |app| {
        app.live && drafts::current(app).is_some()
    });
}

fn open(ui: &mut Ui, id: &str) {
    let id = id.to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until("the conversation", |app| {
        drafts::current(app).is_some() && app.features.composer.open.queue.view.is_some()
    });
}

#[test]
fn a_draft_for_another_device_never_starts_here() {
    let other = Server::start();
    let mut ui = start();
    let project = ui.project("website");
    let invite = ui.call("device.invite", json!({"requestId":"invite"}));
    let join = json!({"requestId":"join","code":invite["code"]});
    ui.tokio.block_on(other.call("device.join", join));
    let found = ui.tokio.block_on(other.call("device.list", json!({})));
    let there = found["deviceId"].as_str().unwrap().to_owned();
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the device", |app| {
        !app.features.composer.devices.is_empty()
    });
    choose(&mut ui, "Project", "website");
    let name = parts::device_name(&there);
    choose(&mut ui, "Runs on", &name);
    ui.press("radio", "Edit and run");
    ui.fill("Message", "only over there");
    assert!(ui.shows("button", "Start with edit access"));

    let refused = |ui: &mut Ui, why: &str| {
        assert!(ui.tree().contains(why), "{}", ui.tree());
        ui.rt().focus_by_role("textbox", "Message");
        enter(ui, Mods::default());
        ui.rt().click_by_role("button", "Start with edit access");
        ui.settle();
        assert_eq!(
            calls(ui, "thread.start") + calls(ui, "remote.thread.start"),
            0
        );
    };
    // Not known yet, as in the moment after launching.
    ui.hold();
    ui.act(|app| {
        let state = &mut app.features.composer;
        state.devices.clear();
        state.devices_listed = false;
    });
    refused(&mut ui, &format!("Checking that {name} is still paired."));

    // Removed while the app was closed.
    ui.call(
        "device.revoke",
        json!({"requestId":"remove","deviceId":there}),
    );
    relaunch(&mut ui, owner);
    lists(&mut ui);
    ui.until("the list", |app| app.features.composer.devices_listed);
    ui.until_shown("textbox", "Message");
    assert_eq!(draft(ui.app(), &Place::New).access, Access::Edit);
    refused(
        &mut ui,
        &format!("{name} isn’t paired any more. Choose where this runs."),
    );
    ui.snap("composer-new-missing");
    ui.audit();

    // Running it here is a new decision, so access starts over.
    choose(&mut ui, "Runs on", "This device");
    assert_eq!(draft(ui.app(), &Place::New).access, Access::None);
    ui.press("button", "Start");
    let id = opened_thread(&mut ui);
    let thread = &server_until(&ui, &id, "completed")["thread"];
    assert_eq!(thread["access"], "none");
    assert_eq!(thread["projectId"], project);
}

#[test]
fn a_steers_words_stay_until_the_agent_has_them() {
    let mut ui = start();
    let first = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    let second = converse(&mut ui, "another");
    until_status(&mut ui, "completed");
    open(&mut ui, &first);
    // The server took this one, then never delivered it.
    let thread = first.clone();
    ui.act(|app| queue::steered(app, thread, "lost".into(), "go left".into()));
    ui.until_shown("button", "Put it back");
    assert!(
        ui.tree()
            .contains("Your steer may not have reached the agent")
    );
    ui.snap("composer-steer-lost");
    ui.audit();
    // It belongs to one conversation, and outlives leaving it, losing the
    // connection and quitting.
    open(&mut ui, &second);
    assert!(!ui.tree().contains("go left"));
    reconnect(&mut ui);
    open(&mut ui, &first);
    ui.until_shown("button", "Put it back");
    relaunch(&mut ui, owner);
    open(&mut ui, &first);
    ui.until_shown("button", "Put it back");
    ui.fill("Message", "Also this.");
    ui.press("button", "Put it back");
    assert_eq!(words(&mut ui), "Also this.\n\ngo left");
    assert!(!ui.shows("button", "Put it back"));
    relaunch(&mut ui, owner);
    open(&mut ui, &first);
    assert_eq!(words(&mut ui), "Also this.\n\ngo left");
    assert!(!ui.shows("button", "Put it back"));
}

#[test]
fn a_steer_says_how_it_ended() {
    let mut ui = start();
    let id = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    let thread = id.clone();
    ui.act(|app| queue::steered(app, thread, "mine".into(), "go left".into()));
    ui.until_shown("button", "Put it back");
    ui.hold();
    let turn = head(ui.app()).unwrap().turn_id.clone();
    for (status, words, back) in [
        ("sending", "The agent hasn’t taken your message yet.", false),
        ("rejected", "The agent didn’t take your steer", true),
        ("interrupted", "may not have reached the agent", true),
        ("teleported", "unknown status (teleported)", true),
    ] {
        let view = json!({
            "turnId": turn, "items": [], "pausedReason": null,
            "steering": {"steerId": "mine", "turnId": turn, "status": status},
        });
        let view = serde_json::from_value(view).unwrap();
        ui.act(|app| app.features.composer.open.queue.view = Some(view));
        assert!(ui.tree().contains(words), "{status}: {}", ui.tree());
        assert_eq!(ui.shows("button", "Put it back"), back, "{status}");
    }
    ui.press("button", "Discard steer");
    assert!(ui.app().features.composer.drafts.steers.is_empty());
}

#[test]
fn a_steer_delivered_out_of_sight_is_let_go() {
    let (mut ui, proxy, _net) = lossy();
    let id = converse(&mut ui, "wait");
    ui.until_shown("button", "Steer");
    ui.fill("Message", "go left");
    proxy.lose_replies(true);
    enter(&mut ui, Mods::default());
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    assert_eq!(words(&mut ui), "go left\n\n");
    proxy.lose_replies(false);
    server_until(&ui, &id, "completed");
    ui.act(|app| app.go(Route::New));
    ui.press("button", "Retry same request");
    let place = Place::Thread(id.clone());
    ui.until("the confirmation", |app| draft(app, &place).is_empty());
    // Accepted isn't delivered, so the words wait for proof.
    let kept = &ui.app().features.composer.drafts.steers[&id];
    assert_eq!(kept[0].text, "go left");
    open(&mut ui, &id);
    ui.until("the proof", |app| {
        app.features.composer.drafts.steers.is_empty()
    });
    assert!(!ui.shows("button", "Put it back"));

    // The queue only knows the latest steer, so the conversation is proof too.
    let items = read(&ui, &id)["items"].clone();
    let items = items.as_array().unwrap();
    let said = items
        .iter()
        .find(|item| item.to_string().contains("go left"));
    let steer = said.unwrap()["itemId"].as_str().unwrap().to_owned();
    ui.act(|app| {
        let state = &mut app.features.composer;
        state.open.queue.stall();
        let kept = drafts::Steer {
            id: steer,
            text: "go left".into(),
            checked: true,
        };
        state.drafts.steers.insert(id, vec![kept]);
        load(app);
    });
    ui.until("the conversation's proof", |app| {
        app.features.composer.drafts.steers.is_empty()
    });
}

#[test]
fn edits_to_queued_prompts_stay_with_them() {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    for (at, prompt) in ["one", "two"].into_iter().enumerate() {
        ui.fill("Message", prompt);
        enter(&mut ui, Mods::default());
        ui.until_shown("button", &format!("Remove prompt {}", at + 1));
    }
    let second = converse(&mut ui, "another");
    until_status(&mut ui, "completed");
    open(&mut ui, &id);
    ui.press("button", "Edit prompt 1");
    ui.fill("Queued prompt 1", " and a half");
    ui.press("button", "Edit prompt 2");
    ui.fill("Queued prompt 2", " again");
    ui.snap("composer-queue-edits");
    ui.audit();
    let shown = |ui: &mut Ui| {
        ui.until_shown("textbox", "Queued prompt 1");
        let tree = ui.tree();
        assert!(tree.contains("one and a half") && tree.contains("two again"));
    };
    open(&mut ui, &second);
    assert!(!ui.tree().contains("and a half"));
    open(&mut ui, &id);
    shown(&mut ui);
    // Access ends, and the same server comes back.
    ui.act(App::disconnect);
    reconnect(&mut ui);
    open(&mut ui, &id);
    shown(&mut ui);
    // Another server never sees them.
    let other = Server::start();
    let api = ui.tokio.block_on(other.owner()).unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("its drafts", |app| drafts::current(app).is_some());
    assert!(ui.app().features.composer.drafts.edits.is_empty());
    relaunch(&mut ui, owner);
    open(&mut ui, &id);
    shown(&mut ui);

    ui.press("button", "Save prompt 1");
    ui.until("the save", |app| {
        app.features.composer.drafts.edits[&id].len() == 1
    });
    let queue = ui.call("queue.list", json!({"threadId":id}));
    assert_eq!(queue["items"][0]["prompt"], "one and a half");
    let item = queue["items"][1]["queueId"].clone();
    ui.call(
        "queue.remove",
        json!({"requestId":"gone","threadId":id,"queueId":item}),
    );
    ui.until_shown("button", "Move to draft");
    ui.snap("composer-queue-orphan");
    ui.audit();
    ui.press("button", "Move to draft");
    assert_eq!(words(&mut ui), "two again");
    assert!(ui.app().features.composer.drafts.edits.is_empty());
}

#[test]
fn a_saved_edit_closes_even_when_its_reply_is_lost() {
    let (mut ui, proxy, _net) = lossy();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "one");
    enter(&mut ui, Mods::default());
    ui.press("button", "Edit prompt 1");
    ui.fill("Queued prompt 1", " more");
    proxy.lose_replies(true);
    ui.press("button", "Save prompt 1");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    // Nothing else arrives until the next save.
    ui.hold();
    assert!(ui.shows("textbox", "Queued prompt 1"));
    proxy.lose_replies(false);
    // Typing on makes it a new edit. Its save replaces the first one, which
    // can't be retried over it.
    ui.fill("Queued prompt 1", " words");
    ui.until("no change under way", |app| !queue::busy(app));
    ui.press("button", "Save prompt 1");
    ui.until("the save", |app| {
        app.features.composer.drafts.edits.is_empty()
    });
    assert!(ui.app().unresolved.is_empty());
    let queue = ui.call("queue.list", json!({"threadId":id}));
    assert_eq!(queue["items"][0]["prompt"], "one more words");

    // Left alone, the queue itself shows that the save arrived.
    ui.until("the new words", |app| {
        let view = app.features.composer.open.queue.view.as_ref();
        view.is_some_and(|view| view.items[0].prompt == "one more words")
    });
    ui.press("button", "Edit prompt 1");
    ui.fill("Queued prompt 1", " again");
    proxy.lose_replies(true);
    ui.press("button", "Save prompt 1");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    proxy.lose_replies(false);
    ui.act(load);
    ui.until("the proof", |app| {
        app.features.composer.drafts.edits.is_empty() && app.unresolved.is_empty()
    });
    let queue = ui.call("queue.list", json!({"threadId":id}));
    assert_eq!(queue["items"][0]["prompt"], "one more words again");
}

fn chmod(path: &std::path::Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn quitting_lists_only_what_the_disk_lacks() {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "one");
    enter(&mut ui, Mods::default());
    ui.press("button", "Edit prompt 1");
    // Nothing typed yet, so nothing to lose.
    ui.act(|app| assert!(unsaved(app).is_empty()));
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    let path = drafts::path(&ui.app().data.clone(), &device);
    let dir = path.parent().unwrap().to_owned();
    ui.act(drafts::save);
    ui.until("the file", |_| path.exists());

    chmod(&dir, 0o500);
    ui.fill("Queued prompt 1", " more");
    ui.act(|app| {
        assert_eq!(unsaved(app), ["an edit to a queued prompt"]);
        assert!(!crate::shell::may_quit(app));
    });
    assert!(ui.tree().contains("lose an edit to a queued prompt"));
    ui.press("button", "Cancel");
    ui.fill("Message", "half a reply");
    ui.act(|app| assert_eq!(unsaved(app), ["a reply", "an edit to a queued prompt"]));

    // Asking saves it when the disk works, without waiting for the timer.
    chmod(&dir, 0o700);
    ui.act(|app| assert!(crate::shell::may_quit(app)));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("one more") && saved.contains("half a reply"));
    assert!(saved.contains(&id));
}

#[test]
fn an_unreadable_draft_file_is_kept() {
    let mut ui = start();
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    let path = drafts::path(&ui.app().data.clone(), &device);
    ui.fill("Message", "from before");
    ui.until("the file", |_| {
        std::fs::read_to_string(&path).is_ok_and(|text| text.contains("from before"))
    });
    let locked = path.clone();
    relaunch(&mut ui, move |ui| {
        chmod(&locked, 0o000);
        owner(ui)
    });
    ui.until("the notice", |app| {
        let aside = path.with_extension("unreadable");
        let name = aside.display().to_string();
        app.notices
            .iter()
            .any(|n| n.text.contains("can’t be read") && n.text.contains(&name))
    });
    ui.until_shown("textbox", "Message");
    assert_eq!(words(&mut ui), "");
    ui.fill("Message", "after");
    ui.until("the new file", |_| {
        std::fs::read_to_string(&path).is_ok_and(|text| text.contains("after"))
    });
    let aside = path.with_extension("unreadable");
    chmod(&aside, 0o600);
    assert!(
        std::fs::read_to_string(&aside)
            .unwrap()
            .contains("from before")
    );

    // When even moving it fails, nothing is written over it.
    let dir = path.parent().unwrap().to_owned();
    let locked = path.clone();
    let shut = dir.clone();
    relaunch(&mut ui, move |ui| {
        chmod(&locked, 0o000);
        chmod(&shut, 0o500);
        owner(ui)
    });
    ui.until_shown("textbox", "Message");
    chmod(&dir, 0o700);
    ui.fill("Message", "nowhere to go");
    assert!(ui.tree().contains("new drafts aren’t being saved"));
    ui.act(|app| assert_eq!(unsaved(app), ["a message for a new conversation"]));
    std::thread::sleep(Duration::from_millis(600));
    ui.settle();
    assert!(ui.tree().contains("new drafts aren’t being saved"));
    chmod(&path, 0o600);
    assert!(std::fs::read_to_string(&path).unwrap().contains("after"));
}

#[test]
fn files_attached_after_sending_stay() {
    let (mut ui, proxy, _net) = lossy();
    ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    ui.press("radio", "Read only");
    let attach = |ui: &mut Ui, name: &str| {
        let file = files::File::new(name, name.into());
        ui.act(|app| send::take(app, &Place::New, vec![file]));
    };
    attach(&mut ui, "first.txt");
    ui.fill("Message", "look at this");
    // Upload it first, so only the message's reply is lost.
    ui.act(|app| {
        app.features.composer.drafts.new.files[0].uploaded = None;
    });
    ui.press("button", "Start");
    opened_thread(&mut ui);
    ui.act(|app| app.go(Route::New));
    choose(&mut ui, "Project", "website");
    ui.fill("Message", "look again");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    proxy.lose_replies(false);
    attach(&mut ui, "second.txt");
    ui.press("button", "Retry same request");
    ui.until("the conversation", |app| app.thread_id().is_some());
    // It belongs to what is written next, there.
    ui.until_shown("button", "Remove second.txt");
    assert!(!ui.shows("button", "Remove first.txt"));
    let left = draft(ui.app(), &Place::New);
    assert!(left.is_empty() && left.access == Access::None);
}

#[test]
fn sending_again_replaces_the_first_attempt() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "once");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until_shown("button", "Retry same request");
    proxy.lose_replies(false);
    ui.press("button", "Start");
    ui.press("button", "Send again");
    ui.until("the conversation", |app| app.thread_id().is_some());
    assert!(!ui.shows("button", "Retry same request"));
    let api = ui.app().api.clone().unwrap();
    assert!(ui.app().unresolved.is_empty() && api.outbox.unresolved().is_empty());
}

#[test]
fn a_narrow_reply_box_keeps_its_buttons_inside() {
    let mut ui = start();
    ui.project("website");
    lists(&mut ui);
    choose(&mut ui, "Project", "website");
    ui.press("radio", "Read only");
    ui.fill("Message", "hello");
    ui.press("button", "Start");
    opened_thread(&mut ui);
    until_status(&mut ui, "completed");
    ui.act(|app| {
        app.inspector.set_width(900.0);
        app.show_pane(crate::Pane::Files);
    });
    ui.resize(1240.0, 800.0);
    ui.fill("Message", "hello again");
    let inside = |ui: &mut Ui, keys: &[&str]| {
        let [left, _, width, _] = bounds(ui, "composer");
        assert!(width < 300.0, "{width}");
        let right = left + width - 16.0;
        let mut last = left + 16.0;
        for key in keys {
            let [x, _, width, _] = bounds(ui, key);
            assert!(width >= 24.0, "{key} is {width} wide");
            assert!(x >= last && x + width <= right, "{key} leaves the box");
            last = x + width;
        }
    };
    for access in ["No project access", "Edit and run"] {
        if access != "No project access" {
            choose(&mut ui, "Access", access);
        }
        let menu = "composer-access-trigger";
        inside(&mut ui, &["composer-attach", menu, "composer-send"]);
        assert!(ui.tree().contains(&format!("\"value\":\"{access}\"")));
    }
    ui.snap("composer-reply-narrowest");
    choose(&mut ui, "Access", "No project access");
    ui.snap("composer-reply-narrowest-none");
    ui.audit();
}

#[test]
fn the_footer_always_names_the_agent() {
    let mut ui = start();
    ui.project("a-project-with-quite-a-long-name");
    lists(&mut ui);
    choose(&mut ui, "Project", "a-project-with-quite-a-long-name");
    ui.press("radio", "Read only");
    // A waiting turn has the longest hint.
    ui.fill("Message", "question");
    ui.press("button", "Start");
    opened_thread(&mut ui);
    until_status(&mut ui, "waiting");
    let full = bounds(&mut ui, "composer-agent")[2];
    assert!(full > 40.0);
    assert!(ui.tree().contains("Return adds to the queue"));
    ui.act(|app| {
        app.inspector.set_width(900.0);
        app.show_pane(crate::Pane::Files);
    });
    for (width, height) in [(1240.0, 800.0), (760.0, 480.0)] {
        ui.resize(width, height);
        // Panels take a moment to reach their width.
        ui.snap(&format!("composer-footer-{width}"));
        let [left, _, room, _] = bounds(&mut ui, "composer-footer");
        assert!(room < 320.0, "{room}");
        assert_eq!(bounds(&mut ui, "composer-agent")[2], full);
        let [x, _, facts, _] = bounds(&mut ui, "composer-facts");
        assert!(facts > 60.0 && x + facts <= left + room, "{facts}");
    }
}

#[test]
fn editing_the_queue_keeps_the_keyboard_on_its_row() {
    let mut ui = start();
    converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    for (n, prompt) in ["one", "two", "three"].iter().enumerate() {
        ui.fill("Message", prompt);
        enter(&mut ui, Mods::default());
        ui.until_shown("button", &format!("Remove prompt {}", n + 1));
    }
    let idle = |app: &App| !queue::busy(app);
    ui.until("the queue", idle);
    ui.space("button", "Edit prompt 2");
    assert_eq!(ui.focused(), "Queued prompt 2");
    ui.fill("Queued prompt 2", "second");
    ui.space("button", "Save prompt 2");
    ui.until_shown("button", "Edit prompt 2");
    ui.settle();
    assert_eq!(ui.focused(), "Edit prompt 2");
    ui.until("the save", idle);
    ui.space("button", "Move prompt 3 up");
    ui.until("the move", idle);
    assert!(ui.focused().starts_with("Move prompt"));
}

fn account(ui: &Ui, name: &str, agent: &str, auth: &str) -> String {
    let input = json!({"requestId": name, "name": name, "agent": agent, "auth": auth});
    ui.call("account.save", input)["accountId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn a_removed_account_is_not_swapped() {
    let mut ui = start();
    let first = account(&ui, "First", "fake", "none");
    let second = account(&ui, "Second", "fake", "none");
    lists(&mut ui);
    ui.fill("Message", "for the first account");
    choose(&mut ui, "Account", "First");
    assert_eq!(
        draft(ui.app(), &Place::New).start.account.as_ref(),
        Some(&first)
    );
    ui.call(
        "account.remove",
        json!({"requestId": "gone", "accountId": first}),
    );
    ui.until("the removal", |app| app.shared.accounts.len() == 1);
    assert!(ui.tree().contains("The account you chose was removed."));
    enter(&mut ui, Mods::default());
    assert_eq!(calls(&mut ui, "thread.start"), 0);
    choose(&mut ui, "Account", "Second");
    ui.press("button", "Start");
    let id = opened_thread(&mut ui);
    assert_eq!(read(&ui, &id)["thread"]["accountId"], second.as_str());
}

/// The state a crash leaves when the command was saved and the draft wasn't.
#[test]
fn a_crash_before_the_draft_is_saved_still_warns() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "only once");
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    let path = drafts::path(&ui.app().data.clone(), &device);
    ui.until("the draft on disk", |_| {
        std::fs::read_to_string(&path).is_ok_and(|text| text.contains("only once"))
    });
    let before = std::fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&before).contains("\"pending\":{"));
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    proxy.lose_replies(false);
    relaunch(&mut ui, |ui| {
        std::fs::write(&path, &before).unwrap();
        owner(ui)
    });
    lists(&mut ui);
    ui.until_shown("textbox", "Message");
    assert_eq!(ui.app().unresolved.len(), 1);
    let warned = ui.tree().contains("This may already have been sent");
    ui.press("button", "Start");
    ui.settle();
    let asked = ui.shows("button", "Send again");
    if !asked {
        opened_thread(&mut ui);
    }
    let made = ui.call("thread.list", json!({}))["threads"]
        .as_array()
        .unwrap()
        .len();
    assert!(warned && asked && made == 1);
}

#[test]
fn a_token_for_one_project_must_choose_it() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let project = net.block_on(server.project("website"));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { server.scoped(&["read", "run"], Some(&project)).await })
    });
    ui.until_shown("textbox", "Message");
    std::thread::sleep(Duration::from_millis(500));
    ui.settle();
    ui.fill("Message", "hello");
    enter(&mut ui, Mods::default());
    assert_eq!(calls(&mut ui, "thread.start"), 0);
    assert!(ui.tree().contains("Choose it."));
}

#[test]
fn a_retry_after_that_crash_clears_the_draft() {
    let (mut ui, proxy, _net) = lossy();
    ui.fill("Message", "only once");
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    let path = drafts::path(&ui.app().data.clone(), &device);
    ui.until("the draft on disk", |_| {
        std::fs::read_to_string(&path).is_ok_and(|text| text.contains("only once"))
    });
    // Words written while its files were uploading were already saved.
    let before = std::fs::read_to_string(&path).unwrap();
    let before = before.replace("only once", "only once\\n\\nthen this");
    proxy.lose_replies(true);
    ui.press("button", "Start");
    ui.until("the uncertain result", |app| !app.unresolved.is_empty());
    proxy.lose_replies(false);
    relaunch(&mut ui, |ui| {
        std::fs::write(&path, &before).unwrap();
        owner(ui)
    });
    lists(&mut ui);
    ui.press("button", "Retry same request");
    ui.until("the receipt", |app| app.unresolved.is_empty());
    let id = opened_thread(&mut ui);
    assert_eq!(super::words(ui.app(), &id), "then this");
}

#[test]
fn files_can_be_taken_off_a_queued_prompt() {
    let mut ui = start();
    let project = ui.project("sample");
    let started = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "prompt": "wait", "projectId": project}),
    );
    let thread = started["threadId"].as_str().unwrap().to_owned();
    server_until(&ui, &thread, "running");
    let file = ui.call(
        "attachment.upload",
        json!({"requestId": "u", "projectId": project, "name": "a.txt", "mediaType": "text/plain",
            "dataBase64": "aGk="}),
    );
    ui.call(
        "queue.add",
        json!({"requestId": "q", "threadId": thread, "turnId": started["turnId"], "prompt": "with a file",
            "attachmentIds": [file["attachmentId"]]}),
    );
    ui.act(|app| app.open_thread(thread.clone()));
    ui.until_shown("button", "Remove files from prompt 1");
    ui.audit();
    ui.snap("composer-queue-files");
    ui.press("button", "Remove files from prompt 1");
    ui.press("button", "Remove files");
    ui.until("the change", |app| {
        let queue = &app.features.composer.open.queue;
        !queue::busy(app)
            && queue
                .view
                .as_ref()
                .is_some_and(|view| view.items.iter().all(|item| item.attachment_ids.is_empty()))
    });
    assert!(!ui.shows("button", "Remove files from prompt 1"));
    let left = ui.call("queue.list", json!({"threadId": thread}));
    assert_eq!(left["items"][0]["prompt"], "with a file");
}

#[test]
fn a_worktree_on_another_device_is_named() {
    let host = Server::start();
    let mut ui = start();
    let (there, _) = ui.pair(&host, "website");
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the device", |app| {
        !app.features.composer.devices.is_empty()
    });
    choose(&mut ui, "Project", "website");
    let device = parts::device_name(&there);
    choose(&mut ui, "Runs on", &device);
    ui.press("radio", "Read only");
    ui.until_says(&format!("works in website’s folder on {device}"));
    choose(&mut ui, "Location", "New worktree");
    ui.until_says(&format!("works in a new worktree of website on {device}"));
}

#[test]
fn queue_controls_keep_focus_nearby() {
    let mut ui = start();
    converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    for (n, prompt) in ["one", "two"].iter().enumerate() {
        ui.fill("Message", prompt);
        enter(&mut ui, Mods::default());
        ui.until_shown("button", &format!("Remove prompt {}", n + 1));
    }
    ui.until("the queue", |app| !queue::busy(app));
    ui.said();
    ui.space("button", "Move prompt 2 up");
    ui.hears("Moved to place 1");
    ui.until_focused("Move prompt 1 up");
    // At the end of the way it does nothing, and Space reaches nothing else.
    ui.key(Key::Text(" ".into()));
    assert_eq!(ui.focused(), "Move prompt 1 up");

    ui.leads("Edit prompt 1", "Queued prompt 1");
    ui.key(Key::Escape);
    ui.until_focused("Edit prompt 1");
    ui.leads("Edit prompt 1", "Queued prompt 1");
    ui.rt().paste("more ");
    ui.settle();
    ui.key(Key::Escape);
    assert_eq!(ui.focused(), "Queued prompt 1");
    assert!(ui.tree().contains("more "));
    ui.leads("Cancel editing prompt 1", "Edit prompt 1");

    ui.leads("Stop", "Message");
    ui.leads("Resume queue", "Message");
}

#[test]
fn removing_a_file_goes_back_to_the_message() {
    let mut ui = start();
    ui.project("sample");
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| !app.shared.projects.is_empty());
    choose(&mut ui, "Project", "sample");
    ui.act(|app| {
        let file = files::File::new("a.txt", b"hello".to_vec());
        send::take(app, &Place::New, vec![file]);
    });
    ui.leads("Remove a.txt", "Message");
    ui.act(|app| {
        app.features.composer.drafts.at(&Place::New).refused = vec!["x.bin isn’t text".into()];
    });
    ui.leads("OK", "Message");
}

#[test]
fn typing_on_after_escape_keeps_an_edit() {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "one");
    enter(&mut ui, Mods::default());
    ui.leads("Edit prompt 1", "Queued prompt 1");
    ui.rt().paste("a careful rewrite");
    ui.settle();
    ui.key(Key::Escape);
    ui.hears("Not saved");
    assert_eq!(ui.focused(), "Queued prompt 1");
    ui.key(Key::Text(" ".into()));
    ui.rt().paste("with more");
    ui.settle();
    let edits = &ui.app().features.composer.drafts.edits[&id];
    let words = &edits.values().next().unwrap().edit.text;
    assert!(words.contains("a careful rewrite with more"), "{words}");
}

#[test]
fn escape_while_an_edit_saves_changes_nothing() {
    let (mut ui, relay) = crate::recovery::through();
    ui.until("agents", |app| !app.shared.agents.is_empty());
    converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "one");
    enter(&mut ui, Mods::default());
    ui.leads("Edit prompt 1", "Queued prompt 1");
    ui.rt().paste("more");
    ui.settle();
    relay.set(crate::recovery::HOLD_REPLY);
    ui.key(Key::Enter);
    ui.key(Key::Escape);
    relay.set(crate::recovery::RELEASE);
    ui.until_focused("Edit prompt 1");
}

#[test]
fn words_that_come_back_take_focus_along() {
    let mut ui = start();
    let first = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    for name in ["Put it back", "Discard steer"] {
        let thread = first.clone();
        ui.act(|app| queue::steered(app, thread, format!("lost{name}"), "go left".into()));
        ui.leads(name, "Message");
    }
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    for name in ["Move to draft", "Discard edit"] {
        ui.fill("Message", "one");
        ui.until("the queue", |app| !queue::busy(app));
        enter(&mut ui, Mods::default());
        ui.press("button", "Edit prompt 1");
        ui.fill("Queued prompt 1", " and a half");
        let queue = ui.call("queue.list", json!({"threadId": id}));
        ui.call(
            "queue.remove",
            json!({
                "requestId": lil_rune_core::fresh_id(),
                "threadId": id,
                "queueId": queue["items"][0]["queueId"],
            }),
        );
        ui.leads(name, "Message");
    }
}

#[test]
fn stopping_another_devices_turn_gives_focus_back() {
    let host = Server::start();
    let mut ui = start();
    let (there, project) = ui.pair(&host, "website");
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    let made = ui.call(
        "remote.thread.start",
        json!({
            "requestId": lil_rune_core::fresh_id(),
            "ownerId": there,
            "projectId": project,
            "agent": "fake",
            "access": "read",
            "prompt": "wait",
        }),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until("it to sync", |app| {
        app.features.composer.open.head.is_some()
    });
    until_status(&mut ui, "running");
    ui.leads("Stop", "Message");
}

/// Type one key at a time, as a person does.
fn typed(ui: &mut Ui, words: &str) {
    for letter in words.chars() {
        ui.key(Key::Text(letter.to_string()));
    }
}

fn tall(ui: &mut Ui, role: &str, name: &str) -> [f32; 4] {
    ui.rt().find_all_by_role(role, name)[0].rect
}

/// What waits for an answer is seen before the queue and a long message.
#[test]
fn an_approval_stays_in_sight_in_a_small_window() {
    for (width, height) in [(760.0, 480.0), (1000.0, 600.0)] {
        let mut ui = start();
        let project = ui.project("shop");
        lists(&mut ui);
        let made = ui.call(
            "thread.start",
            json!({"requestId": "s", "agent": "fake", "access": "edit", "projectId": project,
                "prompt": "ask"}),
        );
        let id = made["threadId"].as_str().unwrap().to_owned();
        server_until(&ui, &id, "waiting");
        for n in 0..5 {
            ui.call(
                "queue.add",
                json!({"requestId": format!("q{n}"), "threadId": id, "turnId": made["turnId"],
                    "prompt": format!("next {n}")}),
            );
        }
        ui.act(|app| app.refresh(&crate::Hint::Everything));
        let open = id.clone();
        ui.act(move |app| app.open_thread(open));
        ui.resize(width, height);
        ui.until_shown("button", "Edit prompt 1");
        ui.fill("Message", &["a line of words"; 8].join("\n"));
        ui.until_shown("button", "Allow once");
        ui.snap(&format!("composer-small-approval-{width}"));
        let log = tall(&mut ui, "log", "Conversation");
        assert!(log[3] >= 200.0, "{log:?}");
        for name in ["Allow once", "Edit prompt 5", "Edit prompt 1"] {
            ui.rt().focus_by_role("button", name);
            // Go on and come back, as the keyboard would.
            for shift in [false, true] {
                ui.rt().key(KeyEvent {
                    key: Key::Tab,
                    mods: Mods {
                        shift,
                        ..Mods::default()
                    },
                });
                ui.settle();
            }
            ui.hold();
            assert_eq!(ui.focused(), name);
            let at = tall(&mut ui, "button", name);
            assert!(at[1] >= 0.0 && at[1] + at[3] <= height, "{name} {at:?}");
        }
        ui.rt().focus_by_role("textbox", "Message");
        ui.hold();
        typed(&mut ui, "x");
        ui.hold();
        ui.snap(&format!("composer-small-message-{width}"));
        ui.audit();
    }
}

/// Words typed while a message is on its way start the next one.
#[test]
fn typing_goes_on_while_a_message_is_sent() {
    use crate::recovery::{HOLD_REPLY, RELEASE};
    let (mut ui, relay) = crate::recovery::through();
    ui.until("agents", |app| !app.shared.agents.is_empty());
    ui.until_shown("textbox", "Message");
    ui.fill("Message", "hello");
    relay.set(HOLD_REPLY);
    enter(&mut ui, Mods::default());
    typed(&mut ui, "do not ");
    assert_eq!(draft(ui.app(), &Place::New).edit.text, "do not ");
    relay.set(RELEASE);
    ui.until("the conversation", |app| app.thread_id().is_some());
    ui.until_focused("Message");
    typed(&mut ui, "delete it");
    let id = ui.app().thread_id().unwrap().to_owned();
    assert_eq!(super::words(ui.app(), &id), "do not delete it");
    assert_eq!(draft(ui.app(), &Place::New).edit.text, "");
    until_status(&mut ui, "completed");

    relay.set(HOLD_REPLY);
    enter(&mut ui, Mods::default());
    typed(&mut ui, "do not ");
    relay.set(RELEASE);
    let place = Place::Thread(id.clone());
    let sent = place.clone();
    ui.until("the reply", move |app| draft(app, &sent).sending.is_none());
    typed(&mut ui, "ever");
    assert_eq!(draft(ui.app(), &place).edit.text, "do not ever");
    assert_eq!(prompts(&read(&ui, &id)), ["hello", "do not delete it"]);
}

/// Without an answer, the message comes back before what was typed since.
#[test]
fn a_lost_message_comes_back_before_newer_words() {
    use crate::recovery::{HOLD, LOSE_REQUEST, PASS};
    let (mut ui, relay) = crate::recovery::through();
    ui.until("agents", |app| !app.shared.agents.is_empty());
    let id = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.fill("Message", "one");
    relay.set(HOLD);
    enter(&mut ui, Mods::default());
    typed(&mut ui, "two");
    std::thread::sleep(Duration::from_millis(300));
    relay.set(LOSE_REQUEST);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    assert_eq!(super::words(ui.app(), &id), "one\n\ntwo");
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.press("button", "Retry same request");
    ui.until("the answer", |app| app.unresolved.is_empty());
    assert_eq!(super::words(ui.app(), &id), "two");
    assert_eq!(prompts(&read(&ui, &id)), ["hello", "one"]);
}

/// The Model field goes away, and a message is no place for its name.
#[test]
fn words_for_another_field_never_reach_the_message() {
    use crate::recovery::{HOLD_REPLY, RELEASE};
    let (mut ui, relay) = crate::recovery::through();
    ui.until("agents", |app| !app.shared.agents.is_empty());
    ui.until_shown("textbox", "Message");
    ui.fill("Message", "hello");
    relay.set(HOLD_REPLY);
    enter(&mut ui, Mods::default());
    ui.rt().focus_by_role("textbox", "Model");
    ui.settle();
    relay.set(RELEASE);
    ui.until("the conversation", |app| app.thread_id().is_some());
    ui.hold();
    typed(&mut ui, "model");
    let id = ui.app().thread_id().unwrap().to_owned();
    assert_eq!(super::words(ui.app(), &id), "");
}

/// A fork that takes a while never moves someone who went on elsewhere.
#[test]
fn a_slow_fork_never_splits_what_is_typed_elsewhere() {
    use crate::recovery::{HOLD_REPLY, RELEASE};
    let (mut ui, relay) = crate::recovery::through();
    ui.until("agents", |app| !app.shared.agents.is_empty());
    let id = converse(&mut ui, "wait");
    until_status(&mut ui, "running");
    ui.fill("Message", "one");
    ui.press("button", "Add to queue");
    ui.until_shown("button", "Edit prompt 1");
    ui.space("button", "Stop");
    until_status(&mut ui, "cancelled");
    ui.until_shown("button", "Fork here");
    ui.until_shown("button", "Resume queue");
    ui.space("button", "Fork here");
    relay.set(HOLD_REPLY);
    ui.space("button", "Fork");
    ui.space("button", "Edit prompt 1");
    ui.until_focused("Queued prompt 1");
    typed(&mut ui, " do not ");
    relay.set(RELEASE);
    ui.until_says("This one stayed open because you’re working in it.");
    typed(&mut ui, "delete it");
    assert_eq!(ui.app().thread_id(), Some(&*id));
    let edits = &ui.app().features.composer.drafts.edits[&id];
    let edits: Vec<_> = edits.values().map(|edit| &*edit.edit.text).collect();
    assert_eq!(edits, ["one do not delete it"]);
}

#[test]
fn a_draft_goes_along_when_its_conversation_is_rewound() {
    let mut ui = start();
    let id = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.until_shown("button", "Rewind to here");
    ui.fill("Message", "my long draft");
    let place = Place::Thread(id.clone());
    let notes = files::File::new("notes.txt", "notes".into()).unwrap();
    ui.act(|app| {
        let draft = app.features.composer.drafts.at(&place);
        draft.files.push(notes);
    });
    ui.space("button", "Rewind to here");
    ui.space("button", "Rewind");
    let old = id.clone();
    ui.until("the copy", move |app| {
        app.thread_id().is_some_and(|id| *id != old)
    });
    let new = ui.app().thread_id().unwrap().to_owned();
    assert_eq!(super::words(ui.app(), &new), "my long draft");
    assert_eq!(super::words(ui.app(), &id), "");
    ui.until_shown("button", "Remove notes.txt");
    assert!(draft(ui.app(), &Place::Thread(id)).files.is_empty());
}

#[test]
fn escape_never_drops_what_is_typed_next() {
    let mut ui = start();
    converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.fill("Message", "typed");
    ui.key(Key::Escape);
    typed(&mut ui, " words");
    let id = ui.app().thread_id().unwrap().to_owned();
    assert_eq!(super::words(ui.app(), &id), "typed words");
}

/// A waiting conversation with five prompts in its queue, in the smallest
/// window.
fn crowded(prompt: &str) -> (Ui, crate::recovery::Relay, String) {
    let (mut ui, relay) = crate::recovery::through();
    ui.until("the agents", |app| !app.shared.agents.is_empty());
    let project = ui.project("shop");
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "edit", "projectId": project,
            "prompt": prompt}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    server_until(&ui, &id, "waiting");
    for n in 0..5 {
        ui.call(
            "queue.add",
            json!({"requestId": format!("q{n}"), "threadId": id, "turnId": made["turnId"],
                "prompt": format!("next {n}")}),
        );
    }
    ui.act(|app| app.refresh(&crate::Hint::Everything));
    let open = id.clone();
    ui.act(move |app| app.open_thread(open));
    ui.until_shown("button", "Edit prompt 5");
    small(&mut ui);
    (ui, relay, id)
}

#[test]
fn every_stop_is_in_sight_in_the_smallest_window() {
    for (prompt, panel) in [("ask", false), ("question", true)] {
        let (mut ui, _relay, id) = crowded(prompt);
        ui.resize(760.0, 480.0);
        if panel {
            ui.act(|app| app.show_pane(crate::Pane::Files));
        }
        let files = ["a.txt", "b.txt"].map(|name| files::File::new(name, name.into()));
        ui.act(move |app| send::take(app, &Place::Thread(id), files.into()));
        ui.fill("Message", &["a line of words"; 8].join("\n"));
        ui.hold();
        ui.tabs_in_sight();
    }
}

/// Notices take room, but never the message box, which still takes keys.
#[test]
fn notices_never_push_the_message_box_out() {
    for losses in 0..3 {
        let (mut ui, relay, _) = crowded("ask");
        ui.resize(760.0, 480.0);
        relay.set(crate::recovery::LOSE_REPLY);
        for n in 0..losses {
            let input: lil_rune_core::protocol::CreateSection = serde_json::from_value(
                json!({"requestId": format!("n{n}"), "name": format!("S{n}")}),
            )
            .unwrap();
            ui.act(move |app| {
                app.send(
                    lil_rune_core::protocol::methods::SECTION_CREATE,
                    input,
                    None,
                    "Create a section",
                    |_, _| {},
                );
            });
        }
        ui.until("the losses", move |app| app.unresolved.len() == losses);
        relay.set(crate::recovery::PASS);
        ui.until("live updates", |app| app.live);
        ui.hold();
        ui.act(|app| {
            app.live = false;
            app.stream_failure = Some(Failure::Offline);
        });
        ui.settle();
        let room = bounds(&mut ui, "composer-room");
        assert!(room[3] >= 60.0 && room[1] + room[3] <= 480.5, "{room:?}");

        ui.snap(&format!("composer-small-notices-{losses}"));
        ui.tabs_in_sight();
    }
}

/// Words that come back go before the ones being typed, not under the caret.
#[test]
fn a_message_that_comes_back_leaves_the_caret_alone() {
    use crate::recovery::{HOLD, LOSE_REQUEST};
    let (mut ui, relay) = crate::recovery::through();
    ui.until("the agents", |app| !app.shared.agents.is_empty());
    let id = converse(&mut ui, "hello");
    until_status(&mut ui, "completed");
    ui.fill("Message", "one");
    relay.set(HOLD);
    enter(&mut ui, Mods::default());
    typed(&mut ui, "delete the file");
    for _ in 0..15 {
        ui.key(Key::Left);
    }
    typed(&mut ui, "do not ");
    // Sending again has to wait, and that is said.
    enter(&mut ui, Mods::default());
    ui.until_says("The last message is still being sent.");
    relay.set(LOSE_REQUEST);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    typed(&mut ui, "ever ");
    assert_eq!(
        super::words(ui.app(), &id),
        "one\n\ndo not ever delete the file"
    );
}

/// A change to a queue can take longer than a look at another conversation.
#[test]
fn a_queue_change_on_its_way_is_remembered() {
    let (mut ui, tap) = crate::recovery::tapped(Server::start());
    ui.until("the agents", |app| !app.shared.agents.is_empty());
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "next");
    enter(&mut ui, Mods::default());
    ui.until_shown("button", "Remove prompt 1");
    ui.until("the queue", |app| !queue::busy(app));
    tap.set("queue.remove", crate::recovery::Act::HoldRequest);
    ui.press("button", "Remove prompt 1");
    ui.press("button", "Remove");
    ui.act(|app| app.go(Route::New));
    assert!(!queue::busy(ui.app()));
    let open = id.clone();
    ui.act(move |app| app.open_thread(open));
    assert!(queue::busy(ui.app()));
    tap.pass();
    ui.until("the change", |app| !queue::busy(app));
    ui.until("the empty queue", |app| {
        app.features.composer.open.queue.waiting() == 0
    });
}

#[test]
fn a_queued_prompt_being_edited_is_in_sight_when_it_has_focus() {
    let (mut ui, _relay, _id) = crowded("question");
    ui.press("button", "Edit prompt 1");
    for (width, height) in [(1240.0, 800.0), (900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
}

/// Connection matters most when something went wrong, and it's the last one.
#[test]
fn every_page_of_the_settings_is_in_reach_in_a_small_window() {
    let (mut ui, relay, _) = crowded("ask");
    relay.set(crate::recovery::LOSE_REPLY);
    for n in 0..3 {
        let input: lil_rune_core::protocol::CreateSection =
            serde_json::from_value(json!({"requestId": format!("n{n}"), "name": format!("S{n}")}))
                .unwrap();
        ui.act(move |app| {
            app.send(
                lil_rune_core::protocol::methods::SECTION_CREATE,
                input,
                None,
                "Create a section",
                |_, _| {},
            );
        });
    }
    ui.until("the losses", |app| app.unresolved.len() == 3);
    ui.act(|app| app.go(crate::Route::Settings(crate::Section::General)));
    for (width, height) in [(900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
}

#[test]
fn a_growing_queue_keeps_the_message_box_in_sight() {
    for (width, height) in [(900.0, 540.0), (760.0, 480.0)] {
        let (mut ui, _relay, id) = crowded("question");
        ui.resize(width, height);
        ui.rt().focus_by_role("textbox", "Message");
        ui.settle();
        ui.type_out("typing");
        for n in 0..4 {
            let read = ui.call("thread.read", json!({"threadId": id}));
            ui.call(
                "queue.add",
                json!({"requestId": format!("more{n}"), "threadId": id,
                    "turnId": read["thread"]["turnId"], "prompt": format!("more {n}")}),
            );
            ui.act(|app| app.refresh(&crate::Hint::Everything));
            ui.until_shown("button", &format!("Edit prompt {}", 6 + n));
            for _ in 0..60 {
                ui.rt().frame(1.0 / 60.0);
            }
            assert_eq!(ui.focused(), "Message");
            let part = ui.in_sight();
            assert!(part > 0.5, "{width}x{height} +{n}: {part}");
        }
    }
}

/// The button goes away while the prompt is on its way.
#[test]
fn queueing_by_keyboard_goes_back_to_the_message() {
    let mut ui = Ui::start();
    converse(&mut ui, "wait");
    until_status(&mut ui, "running");
    ui.fill("Message", "one");
    ui.leads("Add to queue", "Message");
    ui.until_shown("button", "Edit prompt 1");
    ui.type_out("two");
    let id = ui.app().thread_id().unwrap().to_owned();
    assert_eq!(super::words(ui.app(), &id), "two");
}

fn value(ui: &mut Ui, field: &str) -> String {
    ui.until_shown("textbox", field);
    fn find<'a>(node: &'a Value, field: &str) -> Option<&'a Value> {
        if node["name"] == field && node["value"].is_string() {
            return Some(node);
        }
        let mut children = node["children"].as_array()?.iter();
        children.find_map(|child| find(child, field))
    }
    let tree: Value = serde_json::from_str(&ui.tree()).unwrap();
    let node = find(&tree, field).unwrap_or_else(|| panic!("no {field}: {tree}"));
    node["value"].as_str().unwrap_or_default().to_owned()
}

/// The same person changes the prompt on another device.
fn change_elsewhere(ui: &mut Ui, thread: &str, words: &str) {
    let queue = ui.call("queue.list", json!({"threadId": thread}));
    let item = queue["items"][0]["queueId"].clone();
    ui.call(
        "queue.update",
        json!({"requestId": lil_rune_core::fresh_id(), "threadId": thread, "queueId": item, "prompt": words}),
    );
    let words = words.to_owned();
    ui.until("the newer words", move |app| {
        let view = app.features.composer.open.queue.view.as_ref();
        view.is_some_and(|view| view.items[0].prompt == words)
    });
}

#[test]
fn an_edit_never_replaces_newer_words_unseen() {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "deploy to staging");
    enter(&mut ui, Mods::default());
    ui.until_shown("button", "Edit prompt 1");
    ui.press("button", "Edit prompt 1");
    ui.until_shown("textbox", "Queued prompt 1");
    // Nothing was typed, so the editor follows.
    change_elsewhere(&mut ui, &id, "deploy to staging, never production");
    assert_eq!(
        value(&mut ui, "Queued prompt 1"),
        "deploy to staging, never production"
    );
    ui.hears("changed elsewhere");
    ui.fill("Queued prompt 1", ", today");
    change_elsewhere(&mut ui, &id, "deploy nothing");
    assert!(ui.tree().contains("Save shows its words now"));
    ui.snap("composer-queue-newer");
    ui.audit();
    // What it started from is kept too.
    relaunch(&mut ui, owner);
    open(&mut ui, &id);
    ui.until_shown("textbox", "Queued prompt 1");
    ui.press("button", "Save prompt 1");
    assert!(ui.tree().contains("It says now:"), "{}", ui.tree());
    assert!(ui.tree().contains("deploy nothing"));
    ui.audit();
    let prompt = |ui: &Ui| {
        let queue = ui.call("queue.list", json!({"threadId": id}));
        queue["items"][0]["prompt"].as_str().unwrap().to_owned()
    };
    ui.press("button", "Cancel");
    assert_eq!(prompt(&ui), "deploy nothing");
    let mine = "deploy to staging, never production, today";
    assert_eq!(value(&mut ui, "Queued prompt 1"), mine);
    ui.press("button", "Save prompt 1");
    ui.press("button", "Replace");
    ui.until("the save", |app| {
        app.features.composer.drafts.edits.is_empty() && !queue::busy(app)
    });
    assert_eq!(prompt(&ui), mine);
}

/// Replacing newer words by keyboard, as the window runs it.
#[test]
fn replacing_newer_words_keeps_the_place() {
    let mut ui = start();
    ui.rt().poll = crate::shell::spec().poll;
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "deploy to staging");
    enter(&mut ui, Mods::default());
    ui.until_shown("button", "Edit prompt 1");
    ui.space("button", "Edit prompt 1");
    ui.until_focused("Queued prompt 1");
    ui.type_out(" x");
    change_elsewhere(&mut ui, &id, "deploy nothing");
    ui.space("button", "Save prompt 1");
    ui.pause();
    ui.space("button", "Replace");
    ui.until("the save", |app| {
        app.features.composer.drafts.edits.is_empty() && !queue::busy(app)
    });
    ui.until_focused("Edit prompt 1");
}

/// The question exists to show those words, so all of them can be read.
#[test]
fn a_long_newer_prompt_can_be_read_and_answered() {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "deploy to staging");
    enter(&mut ui, Mods::default());
    ui.press("button", "Edit prompt 1");
    ui.fill("Queued prompt 1", " x");
    let long: Vec<_> = (1..=80)
        .map(|n| format!("Step {n}: do it carefully"))
        .collect();
    change_elsewhere(&mut ui, &id, &long.join("\n"));
    for (w, h) in [(1240.0, 800.0), (760.0, 480.0)] {
        ui.resize(w, h);
        ui.press("button", "Save prompt 1");
        ui.pause();
        ui.snap(&format!("confirm-long-{w}"));
        let place = |ui: &mut Ui, end: &str| {
            let all = ui.rt().elements();
            let found = all.iter().find(|e| e.path.ends_with(end));
            found.unwrap_or_else(|| panic!("no {end}")).rect
        };
        let (words, button) = (
            place(&mut ui, "confirm-words"),
            place(&mut ui, "confirm-action"),
        );
        assert!(words[1] + words[3] <= button[1], "{words:?} {button:?}");
        assert!(button[1] + button[3] <= h, "{button:?}");
        assert!(ui.tab_reaches("Replace the newer words?"));
        for _ in 0..20 {
            ui.key(Key::PageDown);
        }
        assert!(ui.scrolled("confirm-words") > 100.0);
        ui.audit();
        ui.press("button", "Cancel");
    }
}

/// A Gemini account may only be used by the owner on the device itself. A
/// paired one is always refused, so the app shouldn't offer Start.
#[test]
fn gemini_on_another_device_is_refused_before_sending() {
    let host = Server::start();
    let mut ui = start();
    let (there, _) = ui.pair(&host, "website");
    let saved = ui.call(
        "account.save",
        json!({"requestId": "gem", "agent": "gemini", "auth": "apiKey", "name": "Gem",
               "credential": "fixture-only-not-a-key"}),
    );
    let account = saved["accountId"].as_str().unwrap().to_owned();
    let begun = std::time::Instant::now();
    while !ui
        .tokio
        .block_on(host.call("account.list", json!({})))
        .to_string()
        .contains(&account)
    {
        assert!(begun.elapsed().as_secs() < 20, "never synced");
        std::thread::sleep(Duration::from_millis(50));
    }
    lists(&mut ui);
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the device", |app| {
        !app.features.composer.devices.is_empty()
    });
    choose(&mut ui, "Runs on", &parts::device_name(&there));
    choose(&mut ui, "Agent", "Gemini");
    choose(&mut ui, "Account", "Gem");
    ui.fill("Model", "gemini-2.5-flash");
    ui.fill("Message", "hello");
    ui.until_says("Gemini runs only on this device");
    assert!(ui.disabled("button", "Start"));
}

#[test]
fn the_newest_queued_prompts_stay_ours() {
    let mut ui = start();
    ui.act(|app| {
        for n in (0..300).rev() {
            drafts::queued(app, format!("{n:03}"));
        }
        let ours = &app.features.composer.drafts.queued;
        assert_eq!(ours.len(), 256);
        assert_eq!(ours.last().map(String::as_str), Some("000"));
    });
}

/// A long question a person really meets, then any other one.
#[test]
fn the_next_question_starts_at_cancel() {
    let mut ui = start();
    ui.rt().poll = crate::shell::spec().poll;
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    ui.fill("Message", "deploy to staging");
    enter(&mut ui, Mods::default());
    ui.press("button", "Edit prompt 1");
    ui.fill("Queued prompt 1", " x");
    let long: Vec<_> = (1..=80).map(|n| format!("Step {n}: go")).collect();
    change_elsewhere(&mut ui, &id, &long.join("\n"));
    ui.space("button", "Save prompt 1");
    ui.pause();
    ui.press("button", "Cancel");
    ui.pause();
    change_elsewhere(&mut ui, &id, "deploy nothing");
    ui.space("button", "Save prompt 1");
    ui.pause();
    ui.snap("next-question");
    assert_eq!(ui.focused(), "Cancel");
    assert!(!ui.tree().contains("This is long"));
}

/// A steer the agent took is proven only by the queue's last steer or the
/// newest turn, so one from an earlier turn is said to be lost.
#[test]
fn a_delivered_steer_isnt_called_lost_after_a_later_one() {
    let mut ui = start();
    let id = converse(&mut ui, "wait");
    ui.until_shown("button", "Steer");
    ui.fill("Message", "go left");
    enter(&mut ui, Mods::default());
    // On to something else before the agent takes it.
    ui.act(|app| app.go(Route::New));
    let done = server_until(&ui, &id, "completed");
    assert!(done.to_string().contains("go left"), "delivered: {done}");
    // Another window goes on, and steers too.
    let next = ui.call(
        "turn.start",
        json!({"requestId": "next", "threadId": id, "prompt": "wait"}),
    );
    server_until(&ui, &id, "running");
    ui.call(
        "turn.steer",
        json!({"requestId": "steer", "threadId": id, "turnId": next["turnId"], "prompt": "go right"}),
    );
    let done = server_until(&ui, &id, "completed");
    assert!(done.to_string().contains("go right"), "{done}");
    let kept = ui.app().features.composer.drafts.steers.contains_key(&id);
    open(&mut ui, &id);
    ui.until("the queue", |app| {
        app.features.composer.open.queue.view.is_some()
    });
    for _ in 0..50 {
        ui.settle();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let tree = ui.tree();
    assert!(
        tree.contains("go left"),
        "the conversation shows it arrived"
    );
    assert!(
        !tree.contains("Your steer may not have reached the agent"),
        "kept before opening: {kept}"
    );
}

/// Someone without the owner's access sees a prompt that waits, in a small
/// window with the panel open.
#[test]
fn a_queued_prompt_can_be_read_whole() {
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
        json!({"requestId":"q","threadId":id,"turnId":turn,
            "prompt":"Tidy the readme.\nThen delete the old branches."}),
    );
    ui.until_shown("button", "Remove prompt 1");
    ui.resize(760.0, 480.0);
    ui.act(|app| app.show_pane(crate::app::Pane::Files));
    ui.pause();
    ui.snap("queue-narrow");
    assert!(ui.tree().contains("Tidy the readme. …"));
    ui.space("button", "Show all of prompt 1");
    ui.snap("queue-whole");
    assert_eq!(ui.focused(), "Show less of prompt 1");
    let tree = ui.tree();
    assert!(
        tree.contains("delete the old branches"),
        "the second line can’t be read anywhere"
    );
}

fn queued_prompts(prompts: &[String]) -> Ui {
    let mut ui = start();
    let id = converse(&mut ui, "question");
    until_status(&mut ui, "waiting");
    let turn = read(&ui, &id)["thread"]["turnId"].clone();
    for (n, prompt) in prompts.iter().enumerate() {
        ui.call(
            "queue.add",
            json!({"requestId":format!("q{n}"),"threadId":id,"turnId":turn,"prompt":prompt}),
        );
    }
    ui.until_shown("button", &format!("Remove prompt {}", prompts.len()));
    ui
}

#[test]
fn a_short_prompt_can_be_read_whole_too() {
    let mut ui = queued_prompts(&["Drop the old staging table".into(), "Then tidy up".into()]);
    ui.resize(760.0, 480.0);
    ui.act(|app| app.show_pane(crate::app::Pane::Files));
    ui.pause();
    ui.snap("queue-short");
    assert!(ui.shows("button", "Show all of prompt 1"));
}

#[test]
fn a_long_prompt_shown_whole_stays_reachable() {
    let long: String = (0..60)
        .map(|n| format!("Line {n} says do step {n} of the long migration.\n"))
        .collect();
    let mut ui = queued_prompts(&[long, "Then tidy up".into()]);
    for (w, h, pane) in [
        (1240.0, 800.0, false),
        (760.0, 480.0, false),
        (760.0, 480.0, true),
    ] {
        ui.resize(w, h);
        ui.act(move |app| {
            if pane {
                app.show_pane(crate::app::Pane::Files)
            }
        });
        ui.pause();
        if ui.shows("button", "Show all of prompt 1") {
            ui.space("button", "Show all of prompt 1");
        }
        ui.pause();
        ui.snap(&format!("whole-{w}-{pane}"));
        ui.tabs_in_sight();
        assert!(ui.tab_reaches("All of prompt 1"));
    }
}

#[test]
fn loading_agents_again_keeps_the_keyboard() {
    let (mut ui, proxy, _net) = lossy();
    ui.until("the lists", |app| accounts::known(app) == Some(true));
    proxy.lose_replies(true);
    ui.act(|app| {
        app.features.accounts.forget();
        app.shared.agents.clear();
        app.refresh(&crate::app::Hint::Everything);
    });
    ui.until_says("The list of agents didn’t load.");
    proxy.lose_replies(false);
    ui.space("button", "Load agents again");
    ui.until("agents", |app| accounts::known(app) == Some(true));
    ui.pause();
    assert!(!ui.shows("button", "Load agents again"));
    ui.until_any_focus();
}

/// The words under the reply name a project without spaces in full.
#[test]
fn a_long_project_name_under_a_reply_is_not_cut() {
    let mut ui = start();
    let name = format!("start-{}end", "project-without-spaces_".repeat(5)).replace('-', "_");
    let project = ui.project("sample");
    let made = ui.call(
        "thread.start",
        json!({"requestId": lil_rune_core::fresh_id(), "projectId": project, "agent": "fake",
            "access": "read", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    server_until(&ui, &id, "completed");
    ui.resize(760.0, 480.0);
    ui.until("lists", |app| {
        app.shared.threads.len() == 1 && app.shared.projects.len() == 1
    });
    open(&mut ui, &id);
    ui.hold();
    ui.act(|app| {
        app.shared.projects[0].name = name.clone();
        app.shared.projects[0].trusted = false;
        app.inspector.set_open(true);
    });
    ui.fill("Message", "go on");
    choose(&mut ui, "Access", "Read only");
    ui.pause();
    ui.snap("reply-untrusted");
    // Cut at its space, the name would be one line that runs off the page.
    let tree: serde_json::Value = serde_json::from_str(&ui.tree()).unwrap();
    fn find(node: &serde_json::Value) -> Option<f64> {
        let name = node["name"].as_str().unwrap_or_default();
        if name.starts_with("Trust start_") {
            return node["bounds"][3].as_f64();
        }
        node["children"].as_array()?.iter().find_map(find)
    }
    let tall = find(&tree).expect("the hint");
    assert!(tall > 50.0, "it takes several lines: {tall}");
}

#[test]
fn projects_that_share_a_name_differ_in_a_new_conversation() {
    let mut ui = start();
    ui.twins();
    ui.until("both", |app| app.shared.projects.len() == 2);
    ui.resize(760.0, 480.0);
    ui.act(|app| app.go(Route::New));
    ui.press("combobox", "Project");
    ui.pause();
    ui.snap("new-projects");
    ui.distinct();
}
