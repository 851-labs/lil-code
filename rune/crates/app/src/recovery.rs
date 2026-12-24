//! Lost requests and lost replies, through a relay in front of the real server.

#![allow(clippy::unwrap_used)]

use crate::{App, Hint, Route, Section, testing::Ui};
use lil_rune_core::{
    Prepared, connect_direct,
    protocol::methods::{self, Method},
    testing::Server,
};
use rune::{Key, KeyEvent, Mods};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub(crate) const PASS: u8 = 0;
/// The server does the work, but nobody hears about it.
pub(crate) const LOSE_REPLY: u8 = 1;
pub(crate) const LOSE_REQUEST: u8 = 2;
/// Requests wait on their way. They're lost once the mode is `LOSE_REQUEST`.
const HOLD: u8 = 3;
/// Replies wait on their way until the mode is `RELEASE`, whatever connects
/// meanwhile.
const HOLD_REPLY: u8 = 4;
const RELEASE: u8 = 5;

pub(crate) struct Relay {
    url: String,
    mode: Arc<AtomicU8>,
    _net: tokio::runtime::Runtime,
}

impl Relay {
    fn new(target: &str) -> Self {
        let net = tokio::runtime::Runtime::new().unwrap();
        let target = target.trim_start_matches("http://").to_owned();
        let listener = net.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mode = Arc::new(AtomicU8::new(PASS));
        let now = mode.clone();
        net.spawn(async move {
            while let Ok((app, _)) = listener.accept().await {
                let (target, now) = (target.clone(), now.clone());
                tokio::spawn(async move {
                    if let Ok(server) = TcpStream::connect(target).await {
                        carry(app, server, &now).await;
                    }
                });
            }
        });
        Self {
            url,
            mode,
            _net: net,
        }
    }

    pub(crate) fn set(&self, mode: u8) {
        self.mode.store(mode, Ordering::SeqCst);
    }
}

async fn carry(mut app: TcpStream, mut server: TcpStream, mode: &AtomicU8) {
    let (mut asked, mut told) = (vec![0; 65536], vec![0; 65536]);
    loop {
        let (to, bytes, lost) = tokio::select! {
            n = app.read(&mut asked) => {
                (&mut server, &asked[..n.unwrap_or(0)], LOSE_REQUEST)
            }
            n = server.read(&mut told) => (&mut app, &told[..n.unwrap_or(0)], LOSE_REPLY),
        };
        if bytes.is_empty() {
            return;
        }
        if lost == LOSE_REQUEST && mode.load(Ordering::SeqCst) == HOLD {
            while mode.load(Ordering::SeqCst) != LOSE_REQUEST {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            return;
        }
        if lost == LOSE_REPLY && mode.load(Ordering::SeqCst) == HOLD_REPLY {
            while mode.load(Ordering::SeqCst) != RELEASE {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        if mode.load(Ordering::SeqCst) == lost || to.write_all(bytes).await.is_err() {
            return;
        }
    }
}

pub(crate) fn through() -> (Ui, Relay) {
    let server = Server::start();
    let relay = Relay::new(&server.url);
    let url = relay.url.clone();
    let ui = Ui::with(server, move |server| {
        Box::pin(async move {
            let token = server.token.clone().into();
            connect_direct(&url, token, None, Some(server.dir.path())).await
        })
    });
    (ui, relay)
}

fn labels(ui: &mut Ui) -> Vec<String> {
    let entries = ui.app().unresolved.iter();
    entries.map(|entry| entry.item.label.clone()).collect()
}

fn retry(ui: &mut Ui, at: usize) {
    let id = ui.app().unresolved[at].item.request_id.clone();
    ui.rt().click(&format!("retry-{id}"));
    ui.settle();
}

const TASKS: &str = "Run tasks on this computer";

fn on_then_off(first: u8) -> (Ui, Relay) {
    let (mut ui, relay) = through();
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    ui.press("switch", TASKS);
    relay.set(first);
    ui.press("button", "Turn on tasks");
    ui.until("the first loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    // Only someone who sees it on can turn it off. Else another window did it.
    if first == LOSE_REQUEST {
        ui.call("task.configure", json!({"requestId": "b", "enabled": true}));
    }
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until_says("Tasks start on their own while");
    relay.set(LOSE_REPLY);
    ui.press("switch", TASKS);
    ui.until("the second loss", |app| app.unresolved.len() == 2);
    relay.set(PASS);
    assert_eq!(labels(&mut ui), ["Turn on tasks", "Turn off tasks"]);
    (ui, relay)
}

#[test]
fn an_older_choice_cant_be_retried_over_a_newer_one() {
    for first in [LOSE_REPLY, LOSE_REQUEST] {
        let (mut ui, _relay) = on_then_off(first);
        ui.until_says("You made a newer choice about this");
        ui.audit();
        ui.snap("recovery-newer-choice");
        // Nothing on screen retries it, and neither does anything else.
        assert_eq!(
            ui.rt()
                .find_all_by_role("button", "Retry same request")
                .len(),
            1
        );
        let older = ui.app().unresolved[0].item.request_id.clone();
        ui.act(move |app| app.retry(&older));
        assert!(!ui.app().unresolved[0].retrying);

        retry(&mut ui, 1);
        ui.until("both to settle", |app| app.unresolved.is_empty());
        assert_eq!(ui.call("task.list", json!({}))["enabled"], false);
    }
}

#[test]
fn a_corrected_folder_stays_corrected() {
    let (mut ui, relay) = through();
    ui.project("shop");
    let (wrong, right) = (ui.server.repository("wrong"), ui.server.repository("right"));
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
    ui.press("button", "Change folder shop");
    for (at, (path, mode)) in [(&wrong, LOSE_REQUEST), (&right, LOSE_REPLY)]
        .into_iter()
        .enumerate()
    {
        ui.rt().focus_by_role("textbox", "Folder path");
        ui.rt().key(KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        ui.fill("Folder path", path.to_str().unwrap());
        ui.press("radio", "Trust this folder");
        relay.set(mode);
        ui.press("button", "Use this folder");
        ui.until("the loss", move |app| app.unresolved.len() == at + 1);
        relay.set(PASS);
    }
    let labels = labels(&mut ui);
    assert!(labels[0].contains("wrong") && labels[1].contains("right"));
    ui.until_says("You made a newer choice about this");
    retry(&mut ui, 1);
    ui.until("both to settle", |app| app.unresolved.is_empty());
    let list = ui.call("project.list", json!({}));
    assert_eq!(list["projects"][0]["path"], right.to_str().unwrap());
}

/// The older command is still on its way when the newer one is confirmed.
#[test]
fn a_late_loss_cant_undo_a_confirmed_choice() {
    use lil_rune_core::{
        Failure, fresh_id,
        protocol::{ConfigureTasks, methods::TASK_CONFIGURE},
    };
    let mut ui = Ui::start();
    let choice = |enabled| ConfigureTasks {
        request_id: fresh_id(),
        enabled,
    };
    let api = ui.app().api.clone().unwrap();
    let older = api
        .prepare(TASK_CONFIGURE, &choice(true), None, "Turn on tasks")
        .unwrap();
    let newer = choice(false);
    ui.act(|app| app.send(TASK_CONFIGURE, newer, None, "Turn off tasks", |_, _| {}));
    ui.until("the newer choice", |app| {
        let log = app.api.as_ref().unwrap().log();
        log.iter().any(|call| call.method == "task.configure")
    });
    std::thread::sleep(Duration::from_millis(50));
    ui.settle();
    ui.act(move |app| {
        app.unresolved.push(crate::app::Unresolved {
            item: older,
            failure: Some(Failure::Unconfirmed),
            retrying: false,
        });
    });
    ui.until_says("You made a newer choice about this");
    assert!(!ui.shows("button", "Retry same request"));
}

/// What Reconnect, a restarted server and the next launch all do.
fn reconnect(ui: &mut Ui, relay: &Relay) {
    let (url, token) = (relay.url.clone(), ui.server.token.clone().into());
    let dir = ui.server.dir.path().to_owned();
    let api = ui
        .tokio
        .block_on(connect_direct(&url, token, None, Some(&dir)));
    let api = api.unwrap();
    ui.act(move |app| app.connected(api));
    ui.until("the refresh stream", |app| app.live);
}

fn menu(ui: &mut Ui, key: &str) {
    for _ in 0..40 {
        ui.rt().frame(1.0 / 60.0);
    }
    let (x, y) = ui
        .rt()
        .find(key)
        .unwrap_or_else(|| panic!("no row {key}\n{}", ui.tree()));
    ui.rt().pointer_move(x, y);
    ui.rt().secondary_down(x, y);
    ui.rt().secondary_up(x, y);
    ui.settle();
}

#[test]
fn a_newer_confirmed_choice_survives_reconnecting() {
    let (mut ui, relay) = through();
    let made = ui.call(
        "thread.start",
        json!({"requestId": "t", "agent": "fake", "prompt": "hi", "projectId": null}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    for name in ["One", "Two"] {
        ui.call("section.create", json!({"requestId": name, "name": name}));
    }
    std::thread::sleep(Duration::from_millis(500));
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the sections", |app| {
        app.shared
            .sidebar
            .as_ref()
            .is_some_and(|s| s.sections.len() == 2)
            && app.shared.threads.len() == 1
    });
    let row = id.clone();
    menu(&mut ui, &row);
    ui.press("menuitem", "Move to section");
    relay.set(HOLD);
    ui.press("menuitemradio", "One");
    std::thread::sleep(Duration::from_millis(300));
    relay.set(PASS);
    menu(&mut ui, &row);
    ui.press("menuitem", "Move to section");
    ui.press("menuitemradio", "Two");
    ui.until("the newer choice", |app| {
        let log = app.api.as_ref().unwrap().log();
        log.iter()
            .any(|call| call.method == "thread.update" && call.failure.is_none())
    });
    relay.set(LOSE_REQUEST);
    ui.until("the older loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.until_says("You made a newer choice about this");
    assert!(!ui.shows("button", "Retry same request"));

    reconnect(&mut ui, &relay);
    assert!(ui.app().unresolved.is_empty());
    let list = ui.call("sidebar.read", json!({}));
    let two = list["sections"].as_array().unwrap().iter();
    let mut two = two.filter(|s| s["name"] == "Two");
    assert_eq!(two.next().unwrap()["threadIds"], json!([id]));
}

#[test]
fn an_unconfirmed_account_stays_listed_after_reconnecting() {
    let (mut ui, relay) = through();
    ui.act(|app| app.go(Route::Settings(Section::Accounts)));
    ui.press("button", "Add account");
    ui.fill("Name", "Work");
    relay.set(LOSE_REPLY);
    ui.press("button", "Add");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    let label = labels(&mut ui).remove(0);
    reconnect(&mut ui, &relay);
    ui.until_says(&format!("Not confirmed: {label}"));
    retry(&mut ui, 0);
    ui.until("the receipt", |app| app.unresolved.is_empty());
    let list = ui.call("account.list", json!({}));
    assert_eq!(list["accounts"].as_array().unwrap().len(), 1);

    // Disconnecting forgets it, but not without a word.
    ui.act(|app| app.go(Route::Settings(Section::Accounts)));
    ui.press("button", "Add account");
    ui.fill("Name", "Home");
    relay.set(LOSE_REPLY);
    ui.press("button", "Add");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    let label = labels(&mut ui).remove(0);
    ui.act(|app| app.disconnect());
    ui.until_says(&format!("Not confirmed: {label}. Check what happened."));
}

#[test]
fn a_retried_invitation_is_shown() {
    let server = Server::with(&["--peer-bind", "127.0.0.1:0"]);
    let relay = Relay::new(&server.url);
    let url = relay.url.clone();
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move {
            let token = server.token.clone().into();
            connect_direct(&url, token, None, Some(server.dir.path())).await
        })
    });
    ui.act(|app| app.go(Route::Settings(Section::Devices)));
    ui.until_shown("button", "Create invitation");
    relay.set(LOSE_REPLY);
    ui.press("button", "Create invitation");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    retry(&mut ui, 0);
    ui.until("the retry", |app| app.unresolved.is_empty());
    ui.until_shown("button", "Copy code");
    // It isn't taken for used because this device is in the group.
    ui.act(|app| app.refresh(&Hint::Everything));
    std::thread::sleep(Duration::from_millis(100));
    ui.settle();
    assert!(ui.shows("button", "Copy code"));
}

#[test]
fn a_corrected_folder_survives_reconnecting() {
    let (mut ui, relay) = through();
    ui.project("shop");
    let (wrong, right) = (ui.server.repository("wrong"), ui.server.repository("right"));
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the project", |app| app.shared.projects.len() == 1);
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
    ui.press("button", "Change folder shop");
    let enter = |ui: &mut Ui, path: &std::path::Path| {
        ui.rt().focus_by_role("textbox", "Folder path");
        ui.rt().key(KeyEvent {
            key: Key::Text("a".into()),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        });
        ui.fill("Folder path", path.to_str().unwrap());
        ui.press("radio", "Trust this folder");
    };
    enter(&mut ui, &wrong);
    relay.set(LOSE_REQUEST);
    ui.press("button", "Use this folder");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    // The person retries, it hangs, and they correct the folder meanwhile.
    relay.set(HOLD);
    retry(&mut ui, 0);
    std::thread::sleep(Duration::from_millis(300));
    relay.set(PASS);
    enter(&mut ui, &right);
    ui.press("button", "Use this folder");
    let place = right.to_str().unwrap().to_owned();
    let at = place.clone();
    ui.until("the right folder", move |app| {
        app.shared.projects[0].path.as_deref() == Some(&*at)
    });
    relay.set(LOSE_REQUEST);
    ui.until("the second loss", |app| {
        app.unresolved.iter().all(|entry| !entry.retrying)
    });
    relay.set(PASS);
    ui.until_says("You made a newer choice about this");
    assert!(!ui.shows("button", "Retry same request"));

    reconnect(&mut ui, &relay);
    assert!(ui.app().unresolved.is_empty());
    let list = ui.call("project.list", json!({}));
    assert_eq!(list["projects"][0]["path"], place);
}

/// Looking at how things are now settles older choices too.
#[test]
fn checking_the_newest_choice_never_offers_an_older_one() {
    let (mut ui, _relay) = on_then_off(LOSE_REPLY);
    let newer = ui.app().unresolved[1].item.request_id.clone();
    ui.rt().click(&format!("dismiss-{newer}"));
    ui.settle();
    assert!(ui.app().unresolved.is_empty());
    assert!(
        ui.app()
            .api
            .as_ref()
            .unwrap()
            .outbox
            .unresolved()
            .is_empty()
    );
}

/// Which older choices a newer one ends the offer to retry, and which it
/// leaves nothing to wonder about.
#[test]
fn newer_choices_are_weighed_against_older_ones() {
    fn made<I: Serialize + DeserializeOwned, O>(
        ui: &mut Ui,
        method: Method<I, O>,
        mut input: serde_json::Value,
    ) -> Prepared {
        input["requestId"] = lil_rune_core::fresh_id().into();
        let input: I = serde_json::from_value(input).unwrap();
        let api = ui.app().api.clone().unwrap();
        api.prepare(method, &input, Some("p"), "x").unwrap()
    }
    let mut ui = Ui::start();
    let ui = &mut ui;
    let mut save = |rest: serde_json::Value| {
        let mut input = json!({"accountId": "a", "agent": "codex", "name": "Work"});
        input
            .as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        made(ui, methods::ACCOUNT_SAVE, input)
    };
    let (rename, key) = (save(json!({})), save(json!({"credential": "sk"})));
    let (clear, renamed) = (save(json!({"clearCredential": true})), save(json!({})));
    let new = save(json!({"accountId": null}));
    let newer = save(json!({"accountId": null}));
    let account = json!({"accountId": "a"});
    let removed = made(ui, methods::ACCOUNT_REMOVE, account.clone());
    let bind = made(
        ui,
        methods::ACCOUNT_BIND,
        json!({"accountId": "a", "connected": true}),
    );
    let unbind = made(
        ui,
        methods::ACCOUNT_BIND,
        json!({"accountId": "a", "connected": false}),
    );

    let approve = |ui: &mut Ui, name: &str| {
        let input = json!({"projectId": "p", "name": name, "executable": "/x", "access": "isolated",
            "programDigest": "d", "tools": []});
        made(ui, methods::MCP_REGISTER, input)
    };
    let revoke = |ui: &mut Ui, id: &str| {
        made(
            ui,
            methods::MCP_REVOKE,
            json!({"projectId": "p", "serverId": id}),
        )
    };
    let (peer, peer_gone, other_gone) = (approve(ui, "peer"), revoke(ui, "1"), revoke(ui, "2"));
    let peer_again = approve(ui, "peer");

    let place = |ui: &mut Ui, to: usize| {
        let input = json!({"threadId": "t", "queueId": "q", "position": to});
        made(ui, methods::QUEUE_UPDATE, input)
    };
    let (up, down) = (place(ui, 1), place(ui, 2));
    let words = json!({"threadId": "t", "queueId": "q", "prompt": "hi"});
    let words = made(ui, methods::QUEUE_UPDATE, words);

    let conversation = |ui: &mut Ui, rest: serde_json::Value| {
        let mut input = json!({"threadId": "t"});
        input
            .as_object_mut()
            .unwrap()
            .extend(rest.as_object().unwrap().clone());
        made(ui, methods::THREAD_UPDATE, input)
    };
    let both = conversation(ui, json!({"pinned": true, "archived": false}));
    let archive = conversation(ui, json!({"archived": true}));

    for (old, new, undoes, settles) in [
        // Sending a key sends the name along, but nobody chose that.
        (&key, &clear, true, true),
        (&key, &renamed, true, false),
        (&rename, &clear, false, false),
        (&rename, &renamed, true, true),
        (&key, &removed, true, true),
        (&new, &newer, false, false),
        (&bind, &unbind, true, true),
        (&removed, &bind, true, false),
        (&key, &bind, false, false),
        (&peer, &peer_gone, true, false),
        (&peer, &peer_again, true, true),
        (&peer_gone, &other_gone, false, false),
        (&peer_gone, &peer_again, false, false),
        (&up, &down, true, true),
        (&up, &words, false, false),
        (&both, &archive, true, false),
        // Never the other way around.
        (&clear, &key, false, false),
    ] {
        let found = (crate::app::undoes(new, old), crate::app::settles(new, old));
        assert_eq!(
            found,
            (undoes, settles),
            "{} {} then {} {}",
            old.method,
            old.body(),
            new.method,
            new.body()
        );
    }
}

/// "Turn on tasks" was lost, and turning them off is confirmed only once its
/// connection is over.
fn off_while_disconnected() -> (Ui, Relay) {
    let (mut ui, relay) = through();
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    ui.press("switch", TASKS);
    relay.set(LOSE_REQUEST);
    ui.press("button", "Turn on tasks");
    ui.until("the first loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.call("task.configure", json!({"requestId": "b", "enabled": true}));
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until_says("Tasks start on their own while");
    relay.set(HOLD_REPLY);
    ui.press("switch", TASKS);
    let start = std::time::Instant::now();
    while ui.call("task.list", json!({}))["enabled"] == true {
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    (ui, relay)
}

#[test]
fn a_choice_confirmed_while_disconnected_still_counts() {
    let (mut ui, relay) = off_while_disconnected();
    let old = ui.app().api.clone().unwrap();
    ui.act(App::disconnect);
    relay.set(RELEASE);
    ui.until("the late reply", |_| old.outbox.unresolved().is_empty());
    reconnect(&mut ui, &relay);
    assert!(labels(&mut ui).is_empty(), "{:?}", labels(&mut ui));
    assert_eq!(ui.call("task.list", json!({}))["enabled"], false);
}

#[test]
fn a_choice_confirmed_after_reconnecting_still_counts() {
    let (mut ui, relay) = off_while_disconnected();
    ui.act(App::disconnect);
    relay.set(PASS);
    reconnect(&mut ui, &relay);
    assert_eq!(labels(&mut ui).len(), 2, "{:?}", labels(&mut ui));
    relay.set(RELEASE);
    ui.until("the late reply", |app| app.unresolved.is_empty());
    ui.until_says("Confirmed: ");
    assert_eq!(ui.call("task.list", json!({}))["enabled"], false);
}

#[test]
fn an_old_model_is_never_paired_with_a_newer_agent() {
    let (mut ui, relay) = through();
    let agent = |ui: &mut Ui, name: &'static str| {
        ui.until("the agent", move |app| {
            let kept = app.shared.preferences.as_ref();
            kept.is_some_and(|p| p.default_agent.as_deref() == Some(name))
        });
    };
    ui.call(
        "preferences.set",
        json!({"requestId": "p", "key": "defaultAgent", "value": "codex"}),
    );
    ui.act(|app| {
        app.refresh(&Hint::Everything);
        app.go(Route::Settings(Section::General));
    });
    agent(&mut ui, "codex");
    ui.fill("Default model", "gpt-5");
    relay.set(LOSE_REQUEST);
    ui.press("button", "Save default model");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.press("combobox", "Default agent");
    ui.press("option", "Claude Code");
    agent(&mut ui, "claude");
    ui.settle();
    let item = ui.app().unresolved[0].item.clone();
    assert!(ui.app().overtaken(&item));
    assert!(!ui.shows("button", "Retry same request"));
}

#[test]
fn pausing_a_task_doesnt_settle_deleting_it() {
    use lil_rune_core::protocol::{DeleteTask, PauseTask};
    let mut ui = Ui::start();
    let api = ui.app().api.clone().unwrap();
    let id = lil_rune_core::fresh_id;
    let delete = DeleteTask {
        request_id: id(),
        task_id: "t".into(),
    };
    let delete = api
        .prepare(methods::TASK_DELETE, &delete, None, "Delete")
        .unwrap();
    std::thread::sleep(Duration::from_millis(5));
    let pause = PauseTask {
        request_id: id(),
        task_id: "t".into(),
        paused: true,
    };
    let pause = api
        .prepare(methods::TASK_PAUSE, &pause, None, "Pause")
        .unwrap();
    assert!(!crate::app::settles(&pause, &delete));
}
