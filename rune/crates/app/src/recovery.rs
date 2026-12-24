//! Lost requests and lost replies, through a relay in front of the real server.

#![allow(clippy::unwrap_used)]

mod elsewhere;
mod late;
mod notices;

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
        Arc, Mutex,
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
pub(crate) const HOLD: u8 = 3;
/// Replies wait on their way until the mode is `RELEASE`, whatever connects
/// meanwhile.
pub(crate) const HOLD_REPLY: u8 = 4;
pub(crate) const RELEASE: u8 = 5;

pub(crate) struct Relay {
    pub(crate) url: String,
    mode: Arc<AtomicU8>,
    _net: tokio::runtime::Runtime,
}

impl Relay {
    pub(crate) fn new(target: &str) -> Self {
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

/// What happens to the requests a [`Tap`] looks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Act {
    Pass,
    HoldRequest,
    HoldReply,
    LoseRequest,
    LoseReply,
}

/// A relay that interferes only with requests that contain a word, so
/// everything else goes on as usual.
pub(crate) struct Tap {
    pub(crate) url: String,
    rule: Arc<Mutex<(&'static str, Act)>>,
    lost: Arc<AtomicU8>,
    _net: tokio::runtime::Runtime,
}

impl Tap {
    pub(crate) fn new(target: &str) -> Self {
        let net = tokio::runtime::Runtime::new().unwrap();
        let target = target.trim_start_matches("http://").to_owned();
        let listener = net.block_on(TcpListener::bind("127.0.0.1:0")).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let rule = Arc::new(Mutex::new(("", Act::Pass)));
        let lost = Arc::new(AtomicU8::new(0));
        let (now, count) = (rule.clone(), lost.clone());
        net.spawn(async move {
            while let Ok((app, _)) = listener.accept().await {
                let (target, now, count) = (target.clone(), now.clone(), count.clone());
                tokio::spawn(async move {
                    if let Ok(server) = TcpStream::connect(target).await {
                        tap(app, server, &now, &count).await;
                    }
                });
            }
        });
        Self {
            url,
            rule,
            lost,
            _net: net,
        }
    }

    pub(crate) fn set(&self, word: &'static str, act: Act) {
        *self.rule.lock().unwrap() = (word, act);
    }

    pub(crate) fn pass(&self) {
        self.set("", Act::Pass);
    }

    /// Wait until something was lost. One that was held isn't at once.
    #[track_caller]
    pub(crate) fn lost(&self) {
        let start = std::time::Instant::now();
        while self.lost.load(Ordering::SeqCst) == 0 {
            assert!(start.elapsed().as_secs() < 10, "nothing was lost");
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}

async fn tap(
    mut app: TcpStream,
    mut server: TcpStream,
    rule: &Mutex<(&'static str, Act)>,
    lost: &AtomicU8,
) {
    let (mut asked, mut told) = (vec![0; 1 << 20], vec![0; 65536]);
    let mut request = Vec::<u8>::new();
    let act = |request: &[u8]| {
        let (word, act) = *rule.lock().unwrap();
        let found = !word.is_empty() && String::from_utf8_lossy(request).contains(word);
        if found { act } else { Act::Pass }
    };
    loop {
        let (to, bytes, hold, lose) = tokio::select! {
            n = app.read(&mut asked) => {
                let bytes = &asked[..n.unwrap_or(0)];
                if bytes.starts_with(b"POST") || bytes.starts_with(b"GET") {
                    request.clear();
                }
                request.extend_from_slice(bytes);
                (&mut server, bytes, Act::HoldRequest, Act::LoseRequest)
            }
            n = server.read(&mut told) => {
                (&mut app, &told[..n.unwrap_or(0)], Act::HoldReply, Act::LoseReply)
            }
        };
        while act(&request) == hold {
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        if act(&request) == lose && !bytes.is_empty() {
            lost.fetch_add(1, Ordering::SeqCst);
            return;
        }
        if bytes.is_empty() || to.write_all(bytes).await.is_err() {
            return;
        }
    }
}

/// An app connected through a [`Tap`], to a server started with these flags.
pub(crate) fn tapped(server: Server) -> (Ui, Tap) {
    let tap = Tap::new(&server.url);
    let url = tap.url.clone();
    let ui = Ui::with(server, move |server| {
        Box::pin(async move {
            let token = server.token.clone().into();
            connect_direct(&url, token, None, Some(server.dir.path())).await
        })
    });
    (ui, tap)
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
pub(crate) fn reconnect(ui: &mut Ui, relay: &Relay) {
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
    // The person retries, it hangs, and they correct the folder meanwhile. A
    // list on its way would hang with it.
    ui.until("the lists", |app| !crate::features::sidebar::busy(app));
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

fn wait(what: &str, mut ready: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The server finished this command, but its answer comes only after the
/// connection ended. True reconnects before the answer, false after.
fn answered_late(ui: &mut Ui, relay: &Relay, again: bool) {
    if again {
        relay.set(PASS);
        reconnect(ui, relay);
    } else {
        ui.act(App::disconnect);
    }
    relay.set(RELEASE);
    if again {
        // A token waits to be shown.
        ui.until("the late answer", |app| {
            app.unresolved.iter().all(|entry| entry.item.confirmed)
        });
    } else {
        ui.until("the late answer", |app| app.link.running() == 0);
        ui.settle();
    }
    relay.set(PASS);
    if !again {
        reconnect(ui, relay);
    }
}

fn ready(ui: &mut Ui) {
    ui.until("the lists", |app| {
        !app.shared.agents.is_empty() && app.shared.preferences.is_some()
    });
}

#[test]
fn a_message_confirmed_late_isnt_sent_twice() {
    for again in [false, true] {
        let (mut ui, relay) = through();
        ready(&mut ui);
        ui.fill("Message", "Delete the old invoices");
        relay.set(HOLD_REPLY);
        ui.press("button", "Start");
        let count = |ui: &Ui| {
            let list = ui.call("thread.list", json!({}));
            list["threads"].as_array().unwrap().len()
        };
        wait("the start", || count(&ui) == 1);
        answered_late(&mut ui, &relay, again);
        if !again {
            ui.until_says("Not shown yet: ");
            ui.until_says("Showing it doesn’t do it again.");
            ui.until_says("This was already sent");
            assert!(ui.shows("button", "Show it") && !ui.tree().contains("didn’t confirm"));
            ui.audit();
            ui.snap("recovery-not-shown");
            retry(&mut ui, 0);
        }
        ui.until("the receipt", |app| app.unresolved.is_empty());
        ui.until("the conversation", |app| app.thread_id().is_some());
        ui.act(|app| app.go(Route::New));
        ui.rt().focus_by_role("textbox", "Message");
        ui.key(Key::Enter);
        assert!(ui.app().confirm.is_none());
        assert_eq!(count(&ui), 1);
    }
}

#[test]
fn a_task_confirmed_late_isnt_made_twice() {
    for again in [false, true] {
        let (mut ui, relay) = through();
        ui.project("shop");
        ui.call(
            "task.configure",
            json!({"requestId": "on", "enabled": true}),
        );
        ui.act(|app| app.refresh(&Hint::Everything));
        ready(&mut ui);
        ui.until("the project", |app| app.shared.projects.len() == 1);
        ui.act(|app| app.go(Route::Settings(Section::Tasks)));
        ui.press("button", "New task");
        ui.fill("Prompt", "Send the invoices");
        ui.press("combobox", "Agent");
        ui.press("option", "Test agent");
        relay.set(HOLD_REPLY);
        ui.press("button", "Create task");
        let count = |ui: &Ui| {
            let list = ui.call("task.list", json!({}));
            list["tasks"].as_array().unwrap().len()
        };
        wait("the task", || count(&ui) == 1);
        answered_late(&mut ui, &relay, again);
        if !again {
            ui.until("the project", |app| app.shared.projects.len() == 1);
            ui.settle();
            retry(&mut ui, 0);
        }
        ui.until("the receipt", |app| app.unresolved.is_empty());
        ui.act(|app| app.go(Route::Settings(Section::Tasks)));
        assert!(!ui.shows("textbox", "Prompt"), "{}", ui.tree());
        assert_eq!(count(&ui), 1);
    }
}

fn save_key(ui: &mut Ui, id: &str, key: Option<&str>, label: &'static str) {
    let input: lil_rune_core::protocol::SaveAccount = serde_json::from_value(json!({
        "requestId": lil_rune_core::fresh_id(), "accountId": id, "name": "Work",
        "agent": "codex", "auth": "apiKey", "credential": key, "clearCredential": key.is_none(),
    }))
    .unwrap();
    ui.act(move |app| app.send(methods::ACCOUNT_SAVE, input, None, label, |_, _| {}));
}

fn key_status(ui: &Ui) -> serde_json::Value {
    ui.call("account.list", json!({}))["accounts"][0]["credentialStatus"].clone()
}

fn with_key() -> (Ui, Relay, String) {
    let (mut ui, relay) = through();
    let made = ui.call(
        "account.save",
        json!({"requestId": "a", "accountId": null, "name": "Work", "agent": "codex",
            "auth": "apiKey", "credential": "sk-first"}),
    );
    ui.act(|app| app.refresh(&Hint::Everything));
    ui.until("the account", |app| app.shared.accounts.len() == 1);
    (ui, relay, made["accountId"].as_str().unwrap().to_owned())
}

#[test]
fn a_removed_key_isnt_put_back_after_a_late_confirmation() {
    let (mut ui, relay, id) = with_key();
    relay.set(LOSE_REQUEST);
    save_key(&mut ui, &id, Some("sk-second"), "Replace the key");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    relay.set(HOLD_REPLY);
    save_key(&mut ui, &id, None, "Remove the key");
    wait("the removal", || key_status(&ui) != "apiKey");
    answered_late(&mut ui, &relay, true);
    ui.until_says("Confirmed: Remove the key");
    assert!(ui.app().unresolved.is_empty());
    assert_ne!(key_status(&ui), "apiKey");
}

#[test]
fn a_removed_key_isnt_put_back_after_reconnecting() {
    let (mut ui, relay, id) = with_key();
    relay.set(HOLD);
    save_key(&mut ui, &id, Some("sk-second"), "Replace the key");
    std::thread::sleep(Duration::from_millis(300));
    relay.set(PASS);
    save_key(&mut ui, &id, None, "Remove the key");
    wait("the removal", || key_status(&ui) != "apiKey");
    std::thread::sleep(Duration::from_millis(200));
    ui.settle();
    relay.set(LOSE_REQUEST);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    for _ in 0..2 {
        assert!(!ui.shows("button", "Retry same request"));
        reconnect(&mut ui, &relay);
        assert_eq!(labels(&mut ui), ["Replace the key"]);
    }
}

#[test]
fn a_late_answer_is_always_said() {
    // One that was listed as unconfirmed when the app disconnected.
    let (mut ui, relay, id) = with_key();
    relay.set(LOSE_REQUEST);
    save_key(&mut ui, &id, None, "Remove the key");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    relay.set(HOLD_REPLY);
    retry(&mut ui, 0);
    wait("the removal", || key_status(&ui) != "apiKey");
    answered_late(&mut ui, &relay, false);
    ui.until_says("Confirmed: Remove the key");

    // One that the server refused.
    relay.set(HOLD_REPLY);
    let input: lil_rune_core::protocol::PauseTask =
        serde_json::from_value(json!({"requestId": "p", "taskId": "gone", "paused": true}))
            .unwrap();
    ui.act(move |app| {
        app.send(
            methods::TASK_PAUSE,
            input,
            None,
            "Pause “backup”",
            |_, _| {},
        )
    });
    std::thread::sleep(Duration::from_millis(400));
    answered_late(&mut ui, &relay, true);
    ui.until("the refusal", |app| app.unresolved.is_empty());
    let notices = ui.app().notices.iter();
    let said: Vec<_> = notices.map(|notice| notice.text.clone()).collect();
    assert!(
        said.iter().any(|text| text.starts_with("Pause “backup”: ")),
        "{said:?}"
    );
}

fn issue(ui: &mut Ui) {
    ui.act(|app| app.go(Route::Settings(Section::Connection)));
    ui.press("radio", "Tokens");
    // What was chosen before a reconnection stays.
    if !crate::features::connection::tokens_chosen(ui.app()) {
        ui.press("checkbox", "Read");
    }
}

#[test]
fn a_token_confirmed_late_is_still_shown() {
    for again in [false, true] {
        let (mut ui, relay) = through();
        issue(&mut ui);
        relay.set(HOLD_REPLY);
        ui.press("button", "Issue token");
        std::thread::sleep(Duration::from_millis(500));
        answered_late(&mut ui, &relay, again);
        ui.press("button", "Show it");
        ui.press("button", "Copy token");
        ui.press("button", "Done");
        assert!(ui.app().unresolved.is_empty());
    }
}

/// A saved request would act wherever the project points when it's repeated.
#[test]
fn nothing_is_retried_in_a_folder_it_wasnt_made_for() {
    for mode in [LOSE_REQUEST, LOSE_REPLY] {
        let (mut ui, relay) = through();
        let project = ui.project("shop");
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.until("the project", |app| app.shared.projects.len() == 1);
        issue(&mut ui);
        ui.press("checkbox", "Read files");
        ui.press("combobox", "Project");
        ui.press("option", "shop");
        relay.set(mode);
        ui.press("button", "Issue token");
        ui.until("the token's loss", |app| app.unresolved.len() == 1);
        let input: lil_rune_core::protocol::StartThread = serde_json::from_value(json!({
            "requestId": "t", "agent": "fake", "prompt": "hi", "projectId": project,
            "access": "edit"}))
        .unwrap();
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
        ui.until("the start's loss", |app| app.unresolved.len() == 2);
        relay.set(PASS);
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.settle();
        assert!(ui.shows("button", "Get that token"));
        // The folder can't change while an agent works in it.
        wait("the turn", || {
            let list = ui.call("thread.list", json!({}));
            let threads = list["threads"].as_array().unwrap();
            threads.iter().all(|thread| thread["status"] != "running")
        });

        let to = ui.server.repository("private");
        ui.call(
            "project.bind",
            json!({"requestId": "b", "projectId": project, "path": to, "trusted": true}),
        );
        ui.act(|app| app.refresh(&Hint::Everything));
        ui.until_says("The project’s folder changed since the last request");
        for _ in 0..2 {
            assert!(!ui.shows("button", "Get that token"));
            assert!(!ui.shows("button", "Retry same request"));
            let ids = ui.app().unresolved.iter();
            let ids: Vec<_> = ids.map(|entry| entry.item.request_id.clone()).collect();
            assert_eq!(ids.len(), 2);
            ui.act(move |app| ids.iter().for_each(|id| app.retry(id)));
            assert!(ui.app().unresolved.iter().all(|entry| !entry.retrying));
            ui.audit();
            ui.snap("recovery-folder-changed");
            // It's still known after a reconnect, even before projects load.
            reconnect(&mut ui, &relay);
            ui.until("the project", |app| app.shared.projects.len() == 1);
            ui.settle();
        }
    }
}

fn lose_a_reply(ui: &mut Ui, relay: &Relay) {
    let made = ui.call(
        "thread.start",
        json!({"requestId": "s", "agent": "fake", "access": "none", "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until_shown("button", "Copy answer");
    relay.set(LOSE_REPLY);
    ui.fill("Message", "again");
    ui.key(Key::Enter);
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    ui.until("the stream", |app| app.live);
    ui.until_shown("button", "Retry same request");
}

/// What's typed elsewhere meanwhile mustn't end up in a message.
#[test]
fn a_finished_retry_never_takes_focus_from_someone_typing() {
    let (mut ui, relay) = through();
    lose_a_reply(&mut ui, &relay);
    relay.set(HOLD_REPLY);
    ui.space("button", "Retry same request");
    ui.rt().focus_by_role("textbox", "Search conversations");
    ui.settle();
    relay.set(RELEASE);
    ui.until("the receipt", |app| app.unresolved.is_empty());
    for _ in 0..40 {
        ui.settle();
        assert_eq!(ui.focused(), "Search conversations");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Someone who waited for it goes on with the message.
    let (mut ui, relay) = through();
    lose_a_reply(&mut ui, &relay);
    ui.leads("Retry same request", "Message");
}

#[test]
fn settling_a_notice_in_settings_leaves_focus_there() {
    for press in ["I checked it", "Retry same request"] {
        let (mut ui, relay) = through();
        lose_a_reply(&mut ui, &relay);
        ui.act(|app| app.go(Route::Settings(Section::Tasks)));
        ui.leads(press, "Tasks");
    }
}

#[test]
fn a_name_keeps_focus_while_its_saved() {
    let (mut ui, relay) = through();
    ui.call(
        "account.save",
        json!({"requestId": "h", "agent": "codex", "auth": "subscription", "name": "Home"}),
    );
    ui.act(|app| app.go(Route::Settings(Section::Accounts)));
    ui.leads("Rename Home", "Name");
    ui.rt().paste("work");
    ui.settle();
    relay.set(HOLD_REPLY);
    ui.key(Key::Enter);
    ui.key(Key::Text(" ".into()));
    assert_eq!(ui.focused(), "Name");
    assert!(ui.shows("button", "Cancel"));
    relay.set(RELEASE);
    ui.until("the new name", |app| {
        app.shared.accounts.iter().any(|a| a.name.contains("work"))
    });
}
