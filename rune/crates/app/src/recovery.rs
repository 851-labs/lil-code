//! Lost requests and lost replies, through a relay in front of the real server.

#![allow(clippy::unwrap_used)]

use crate::{Hint, Route, Section, testing::Ui};
use lil_rune_core::{connect_direct, testing::Server};
use rune::{Key, KeyEvent, Mods};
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

const PASS: u8 = 0;
/// The server does the work, but nobody hears about it.
const LOSE_REPLY: u8 = 1;
const LOSE_REQUEST: u8 = 2;

struct Relay {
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

    fn set(&self, mode: u8) {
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
        if mode.load(Ordering::SeqCst) == lost || to.write_all(bytes).await.is_err() {
            return;
        }
    }
}

fn through() -> (Ui, Relay) {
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
