use super::{
    METHODS, State, Tab, connect,
    connect::Page,
    saved::{self, TOKEN, Way},
};
use crate::{App, Route, Section, testing::Ui};
use lil_rune_core::{
    Endpoint, Failure, MemorySecrets, Profile, SecretStore, ServiceProblem, ServiceState,
    connect_direct, fresh_id,
    protocol::{Accounts, Projects, methods},
    testing::{LossyProxy, Server, binary},
};
use rune::{TextEdit, clipboard};
use serde_json::json;
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use zeroize::Zeroizing;

/// Scroll a control into view, then press it.
#[track_caller]
fn press(ui: &mut Ui, role: &str, name: &str) {
    ui.until_shown(role, name);
    // Everything pressed here must also be reachable by keyboard.
    ui.rt().focus_by_role(role, name);
    let scroll = rune::a11y::Action::ScrollIntoView;
    ui.rt()
        .accessibility_action_by_role(role, name, scroll, None)
        .unwrap();
    // A smooth scroll takes a few frames.
    for _ in 0..40 {
        ui.rt().frame(1.0 / 60.0);
    }
    ui.press(role, name);
}

/// Paste into a masked field. Rune leaves those out of `Ui::fill`'s lookup.
#[track_caller]
fn fill_secret(ui: &mut Ui, name: &str, words: &str) {
    ui.until_shown("button", "Connect");
    ui.rt().click(&name.to_lowercase());
    ui.settle();
    ui.rt().paste(words);
    ui.settle();
}

/// The shared notice's close button is the kit's, and below the target size.
fn dismiss_notices(ui: &mut Ui) {
    ui.act(|app| app.notices.clear());
    for _ in 0..40 {
        ui.rt().frame(1.0 / 60.0);
    }
}

fn settings(ui: &mut Ui, tab: &str) {
    ui.act(|app| app.go(Route::Settings(Section::Connection)));
    press(ui, "radio", tab);
}

fn state(ui: &mut Ui) -> &State {
    &ui.app().features.connection
}

fn problem(ui: &mut Ui) -> Option<Failure> {
    let problem = state(ui).setup.problem.as_ref();
    problem.map(|(failure, _)| failure.clone())
}

/// Wait until the current choice is on disk, then read it.
fn saved(ui: &mut Ui) -> saved::Saved {
    ui.until("the saved choice", |app| {
        let state = &app.features.connection;
        state.keeping == 0 && state.writer.idle()
    });
    let data = ui.app().data.clone();
    saved::read(&data).unwrap().unwrap()
}

/// Start over as the next launch would, keeping the data and credentials.
fn relaunch(ui: &mut Ui) {
    saved(ui);
    ui.act(|app| {
        connect::cancel(app);
        app.disconnect();
        app.notices.clear();
        app.revoked = false;
        app.features.connection = State::default();
        super::launch(app);
    });
}

/// Every readable byte the app wrote.
fn assert_no_file_holds(dir: &Path, secret: &str) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            assert_no_file_holds(&path, secret);
        } else if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            let found = bytes.windows(secret.len()).any(|w| w == secret.as_bytes());
            assert!(!found, "a secret is in {}", path.display());
        }
    }
}

/// No file, notice, log line or label may hold it.
#[track_caller]
fn assert_private(ui: &mut Ui, secret: &str) {
    assert!(secret.len() > 20);
    assert!(!ui.tree().contains(secret), "a secret is in the window");
    let app = ui.app();
    let notices: Vec<_> = app.notices.iter().map(|n| n.text.as_str()).collect();
    assert!(!notices.join("\n").contains(secret));
    if let Some(api) = &app.api {
        assert!(!format!("{:?}", api.log()).contains(secret));
    }
    let data = app.data.clone();
    assert_no_file_holds(&data, secret);
}

/// Remembers every value saved, so a test can look for them elsewhere.
#[derive(Default)]
struct Watched(MemorySecrets, Mutex<Vec<Vec<u8>>>);

impl SecretStore for Watched {
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.0.load(key)
    }
    fn save(&self, key: &str, value: &[u8]) -> Result<(), Failure> {
        self.1.lock().unwrap().push(value.to_vec());
        self.0.save(key, value)
    }
    fn delete(&self, key: &str) -> Result<(), Failure> {
        self.0.delete(key)
    }
}

/// Stops the background server even when a test fails.
struct Running(Profile, Endpoint);

impl Running {
    /// Start it again. The server gives itself seconds to answer, which a busy
    /// computer can miss, so look again like a person would.
    fn again(&self, ui: &Ui, launch: lil_rune_core::Launch, data: &std::path::Path) -> Endpoint {
        for _ in 0..5 {
            let start = lil_rune_core::connect_managed;
            let work = start(self.0.clone(), launch.clone(), data, 0);
            match ui.tokio.block_on(work) {
                Err(Failure::Unconfirmed) => {}
                api => return api.unwrap().endpoint().unwrap().clone(),
            }
        }
        panic!("the server didn’t start");
    }

    fn of(ui: &mut Ui) -> Self {
        let api = ui.app().api.clone().unwrap();
        Self(
            api.profile().unwrap().clone(),
            api.endpoint().unwrap().clone(),
        )
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let net = tokio::runtime::Runtime::new().unwrap();
        net.block_on(self.0.stop(&self.1)).ok();
    }
}

fn pick(ui: &mut Ui, path: &Path) {
    ui.rt().resolve_file_dialog(Some(path.into())).unwrap();
    ui.settle();
}

/// Set up this computer by pressing what a person would. Nothing starts yet.
fn choose_mac(ui: &mut Ui) {
    press(ui, "button", "Use this Mac");
    ui.until("the missing program", |app| {
        app.features.connection.setup.busy.is_none()
    });
    assert_eq!(problem(ui), Some(ServiceProblem::Helper.into()));
    press(ui, "button", "Choose program…");
    pick(ui, &binary().canonicalize().unwrap());
    ui.until("the first look", |app| {
        app.features.connection.setup.service.is_some()
    });
}

fn start_mac(ui: &mut Ui) -> Running {
    choose_mac(ui);
    press(ui, "button", "Start server");
    ui.until("a live managed server", |app| app.live);
    Running::of(ui)
}

fn choose_address(ui: &mut Ui, url: &str, token: &str) {
    press(ui, "button", "Connect to a server");
    ui.fill("Address", url);
    fill_secret(ui, "Token", token);
}

#[track_caller]
fn refused(ui: &mut Ui) -> Failure {
    press(ui, "button", "Connect");
    ui.until("the refusal", |app| {
        let setup = &app.features.connection.setup;
        setup.busy.is_none() && setup.problem.is_some()
    });
    assert!(ui.app().api.is_none());
    problem(ui).unwrap()
}

#[test]
fn nothing_starts_before_a_press_on_the_first_launch() {
    let mut ui = Ui::unconnected(Server::start());
    ui.act(super::launch);
    ui.until("the empty launch", |app| {
        app.features.connection.setup.busy.is_none()
    });
    assert_eq!(state(&mut ui).setup.page, Page::Choice);
    ui.snap("connection-choice");
    ui.audit();
    ui.rt().set_viewport((760.0, 480.0), 2.0);
    ui.settle();
    ui.audit();
    ui.snap("connection-choice-small");
    choose_mac(&mut ui);
    // Looking and picking a program still started nothing.
    assert_eq!(state(&mut ui).setup.service, Some(ServiceState::Vacant));
    let data = ui.app().data.clone();
    assert!(!data.join("Server").exists());
}

#[test]
fn the_managed_server_starts_reconnects_and_stops_from_the_window() {
    let mut ui = Ui::unconnected(Server::start());
    let secrets = Arc::new(Watched::default());
    let store = secrets.clone();
    ui.act(move |app| app.secrets = store);
    press(&mut ui, "button", "Use this Mac");
    ui.until_shown("button", "Choose program…");
    ui.snap("connection-mac-missing");
    ui.audit();
    press(&mut ui, "button", "Back");
    choose_mac(&mut ui);
    ui.snap("connection-mac");
    ui.audit();

    // A wrong option is named before anything starts.
    press(&mut ui, "button", "Server options");
    ui.fill("Codex path", "/no/such/codex");
    ui.snap("connection-mac-options");
    ui.audit();
    ui.act(connect::connect_mac);
    ui.until("the named option", |app| {
        app.features.connection.setup.problem.is_some()
    });
    assert!(matches!(problem(&mut ui), Some(Failure::Invalid(words)) if words.contains("Codex")));
    assert_eq!(state(&mut ui).setup.service, Some(ServiceState::Vacant));
    ui.act(|app| app.features.connection.setup.fields.tools[0].clear());

    press(&mut ui, "button", "Start server");
    ui.until("a live managed server", |app| app.live);
    let running = Running::of(&mut ui);
    assert!(running.1.ours);
    let file = saved(&mut ui);
    assert_eq!((file.way, file.reconnect), (Some(Way::Mac), true));

    settings(&mut ui, "Server");
    ui.until("the grant", |app| {
        app.features.connection.server.methods.is_some()
    });
    let tree = ui.tree();
    let id = ui.app().api.as_ref().unwrap().device_id().to_owned();
    assert!(tree.contains(&id) && tree.contains(&running.1.url));
    assert!(tree.contains("Organize") && tree.contains("This app"));
    ui.snap("connection-server");
    ui.audit();
    press(&mut ui, "button", "Verify again");
    ui.until("a verified server", |app| {
        app.features.connection.server.checked()
    });

    // The next launch joins the same run without a press, and may stop it.
    relaunch(&mut ui);
    ui.until("the same server", |app| app.live);
    let api = ui.app().api.clone().unwrap();
    assert_eq!(api.endpoint().unwrap().instance_id, running.1.instance_id);
    assert!(connect::may_stop(ui.app()));

    // Renewing uses a different client.
    let before = api.grant.as_ref().unwrap().client_id.clone();
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Renew access…");
    assert_eq!(state(&mut ui).saved.generation, 0);
    press(&mut ui, "button", "Renew access");
    ui.until("new access", move |app| {
        let grant = app.api.as_ref().and_then(|api| api.grant.as_ref());
        app.live && grant.is_some_and(|grant| grant.client_id != before)
    });
    assert_eq!(state(&mut ui).saved.generation, 1);
    assert_eq!(ui.app().route, Route::Settings(Section::Connection));

    for value in secrets.1.lock().unwrap().iter() {
        let value: serde_json::Value = serde_json::from_slice(value).unwrap();
        for name in ["controlKey", "passphrase"] {
            if let Some(secret) = value[name].as_str() {
                assert_private(&mut ui, secret);
            }
        }
    }

    press(&mut ui, "button", "Stop server…");
    press(&mut ui, "button", "Cancel");
    assert!(ui.app().api.is_some());
    press(&mut ui, "button", "Stop server…");
    ui.snap("connection-stop");
    press(&mut ui, "button", "Stop server");
    ui.until("the stop", |app| {
        app.api.is_none() && app.features.connection.setup.service.is_some()
    });
    assert_eq!(state(&mut ui).setup.service, Some(ServiceState::Vacant));

    // They stopped it, so the next launch leaves it alone.
    relaunch(&mut ui);
    ui.until("a look without a start", |app| {
        app.features.connection.setup.service.is_some()
    });
    assert_eq!(state(&mut ui).setup.service, Some(ServiceState::Vacant));
    assert!(ui.app().api.is_none());
}

#[test]
fn a_busy_server_refuses_to_stop_and_stays_connected() {
    let mut ui = Ui::unconnected(Server::start());
    let running = start_mac(&mut ui);
    let thread: Arc<Mutex<Option<String>>> = Arc::default();
    let found = thread.clone();
    ui.act(move |app| {
        let input = serde_json::from_value(json!({
            "requestId": fresh_id(), "projectId": null, "location": {"kind": "local"},
            "agent": "fake", "accountId": null, "model": null, "access": "none",
            "prompt": "wait", "attachmentIds": []
        }))
        .unwrap();
        app.send(methods::THREAD_START, input, None, "Start", move |_, r| {
            *found.lock().unwrap() = Some(r.unwrap().turn_id);
        });
    });
    let started = thread.clone();
    ui.until("a running turn", move |_| started.lock().unwrap().is_some());
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Stop server…");
    press(&mut ui, "button", "Stop server");
    ui.until("the refusal", |app| {
        app.features.connection.setup.problem.is_some()
    });
    assert_eq!(problem(&mut ui), Some(ServiceProblem::Busy.into()));
    assert!(ui.app().api.is_some() && ui.app().live);
    ui.snap("connection-busy");
    ui.audit();
    drop(thread);
    let api = ui.app().api.clone().unwrap();
    // Let the guard stop it.
    ui.tokio.block_on(async {
        let list = api
            .read_json(
                methods::THREAD_LIST,
                &serde_json::from_value(json!({"includeArchived": true})).unwrap(),
                None,
            )
            .await
            .unwrap();
        let input = json!({
            "requestId": fresh_id(), "threadId": list["threads"][0]["threadId"],
            "turnId": list["threads"][0]["turnId"]
        });
        let item = lil_rune_core::Prepared::new(
            methods::TURN_CANCEL,
            &serde_json::from_value(input).unwrap(),
            lil_rune_core::Authority::Owner,
            "Stop",
        )
        .unwrap();
        api.send(&item).await.unwrap();
        for _ in 0..100 {
            if running.0.stop(&running.1).await.is_ok() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the server stayed busy");
    });
}

#[test]
fn other_options_are_offered_the_running_ones() {
    let mut ui = Ui::unconnected(Server::start());
    let _running = start_mac(&mut ui);
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Disconnect…");
    press(&mut ui, "button", "Disconnect");
    ui.until("the running server", |app| {
        matches!(
            app.features.connection.setup.service,
            Some(ServiceState::Ready(_))
        )
    });
    assert!(ui.app().api.is_none());
    press(&mut ui, "button", "Server options");
    press(&mut ui, "checkbox", "Let agents use the network");
    ui.snap("connection-mac-options-end");
    ui.act(connect::connect_mac);
    ui.until("the mismatch", |app| {
        app.features.connection.setup.problem.is_some()
    });
    assert_eq!(problem(&mut ui), Some(ServiceProblem::Configuration.into()));
    ui.snap("connection-options-differ");
    ui.audit();
    press(&mut ui, "button", "Connect with its options");
    ui.until("the running server's options", |app| app.live);
    // That choice lasts, so a relaunch doesn't stop at the same question.
    relaunch(&mut ui);
    ui.until("the same choice", |app| app.live);
}

#[test]
fn removed_managed_access_needs_a_confirmed_renewal() {
    let mut ui = Ui::unconnected(Server::start());
    let _running = start_mac(&mut ui);
    let own = ui.app().api.as_ref().unwrap().grant.clone().unwrap();
    settings(&mut ui, "Tokens");
    ui.fill("Client ID", &own.client_id);
    assert!(ui.tree().contains("This is the access you’re using"));
    press(&mut ui, "button", "Revoke client…");
    assert!(ui.tree().contains("Revoke the access you’re using?"));
    press(&mut ui, "button", "Revoke");
    ui.until("the removal", |app| app.revoked);
    assert!(ui.app().api.is_none() && ui.app().shared.threads.is_empty());
    dismiss_notices(&mut ui);
    ui.snap("connection-revoked");
    ui.audit();
    press(&mut ui, "button", "Renew access…");
    press(&mut ui, "button", "Renew access");
    ui.until("new access", |app| app.live);
    let now = ui.app().api.as_ref().unwrap().grant.clone().unwrap();
    assert_ne!(now.client_id, own.client_id);
    assert!(!ui.app().revoked);
}

#[test]
fn a_direct_connection_is_typed_saved_and_restored() {
    let mut ui = Ui::unconnected(Server::start());
    let (url, token) = (ui.server.url.clone(), ui.server.token.clone());
    choose_address(&mut ui, &url, &token);
    ui.snap("connection-address");
    ui.audit();
    assert_private(&mut ui, &token);
    press(&mut ui, "button", "Connect");
    ui.until("a live connection", |app| app.live);
    assert!(state(&mut ui).setup.fields.token.is_empty());
    let secrets = ui.app().secrets.clone();
    let file = saved(&mut ui);
    assert_eq!(
        secrets.load(TOKEN).unwrap().unwrap().as_slice(),
        format!("{url}\n{token}").as_bytes()
    );
    assert_private(&mut ui, &token);
    let device = ui.app().api.as_ref().unwrap().device_id().to_owned();
    assert_eq!((file.way, file.token_kept), (Some(Way::Address), true));
    assert_eq!(file.device_id, Some(device));

    settings(&mut ui, "Server");
    assert!(ui.tree().contains("Owner"));
    assert!(!ui.shows("button", "Stop server…"));
    ui.snap("connection-direct");
    press(&mut ui, "button", "Reconnect…");
    press(&mut ui, "button", "Reconnect");
    ui.until("a second connection", |app| {
        app.live && app.features.connection.setup.busy.is_none()
    });
    assert_eq!(ui.app().route, Route::Settings(Section::Connection));

    relaunch(&mut ui);
    ui.until("the saved connection", |app| app.live);

    // Disconnecting lasts until the person asks again.
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Disconnect…");
    press(&mut ui, "button", "Disconnect");
    assert!(ui.app().api.is_none());
    relaunch(&mut ui);
    ui.until_shown("button", "Connect");
    assert!(ui.app().api.is_none());
    press(&mut ui, "button", "Connect");
    ui.until("the saved token", |app| app.live);

    // The saved token never goes to another address.
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Disconnect…");
    press(&mut ui, "button", "Disconnect");
    ui.act(|app| {
        app.features.connection.setup.fields.url = TextEdit::new("http://127.0.0.1:9");
    });
    let missing = |ui: &mut Ui| {
        press(ui, "button", "Connect");
        ui.until("the missing field", |app| {
            app.features.connection.setup.missing.is_some()
        });
        assert_eq!(ui.focused(), "Token");
        assert_eq!(ui.described(), "Enter the token for this server.");
    };
    missing(&mut ui);
    ui.act(move |app| app.features.connection.setup.fields.url = TextEdit::new(url));
    press(&mut ui, "button", "Forget saved token");
    ui.until("an empty entry", move |_| {
        secrets.load(TOKEN).unwrap().is_none()
    });
    missing(&mut ui);
}

#[test]
fn a_wrong_token_is_cleared_and_explained() {
    let mut ui = Ui::unconnected(Server::start());
    let url = ui.server.url.clone();
    let wrong = "wrong-token-that-must-stay-private";
    choose_address(&mut ui, &url, wrong);
    let failure = refused(&mut ui);
    assert!(failure.revoked(), "{failure:?}");
    assert!(state(&mut ui).setup.fields.token.is_empty());
    assert!(ui.tree().contains("The server didn’t accept this token"));
    let secrets = ui.app().secrets.clone();
    assert!(secrets.load(TOKEN).unwrap().is_none());
    assert_private(&mut ui, wrong);
    ui.snap("connection-wrong-token");
    ui.audit();
    // The fields stay usable.
    let token = ui.server.token.clone();
    fill_secret(&mut ui, "Token", &token);
    press(&mut ui, "button", "Connect");
    ui.until("the right token", |app| app.live);
}

#[test]
fn a_wrong_device_and_a_missing_server_are_told_apart() {
    let mut ui = Ui::unconnected(Server::start());
    let (url, token) = (ui.server.url.clone(), ui.server.token.clone());
    choose_address(&mut ui, &url, &token);
    ui.fill("Device ID", "another-device");
    assert_eq!(refused(&mut ui), ServiceProblem::Changed.into());
    assert!(ui.tree().contains("A different server answered"));
    // The token was accepted, so the person doesn't retype it.
    assert!(!state(&mut ui).setup.fields.token.is_empty());

    let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = unused.local_addr().unwrap().port();
    drop(unused);
    ui.act(move |app| {
        app.features.connection.setup.fields.url = TextEdit::new(format!("http://127.0.0.1:{port}"))
    });
    assert_eq!(refused(&mut ui), Failure::Offline);
    assert!(ui.tree().contains("Nothing is answering"));
    ui.snap("connection-unreachable");

    ui.act(|app| {
        app.features.connection.setup.fields.url = TextEdit::new("http://example.com");
    });
    assert!(matches!(refused(&mut ui), Failure::Invalid(words) if words.contains("loopback")));
    // Leaving the page drops the token.
    press(&mut ui, "button", "Back");
    assert!(state(&mut ui).setup.fields.token.is_empty());
    assert_private(&mut ui, &token);
}

fn issue_directly(ui: &Ui, scopes: &[&str]) -> (String, String) {
    let issued = ui.call(
        "client.issue",
        json!({"requestId": fresh_id(), "scopes": scopes}),
    );
    let part = |name: &str| issued[name].as_str().unwrap().to_owned();
    (part("clientId"), part("token"))
}

#[test]
fn revocation_while_connected_clears_everything_and_offers_a_way_back() {
    let mut ui = Ui::unconnected(Server::start());
    let (client, token) = issue_directly(&ui, &["read"]);
    let url = ui.server.url.clone();
    choose_address(&mut ui, &url, &token);
    press(&mut ui, "button", "Connect");
    ui.until("a live connection", |app| app.live);
    settings(&mut ui, "Tokens");
    assert!(ui.tree().contains("Only the owner can issue tokens"));
    ui.snap("connection-tokens-denied");

    ui.call(
        "client.revoke",
        json!({"requestId": fresh_id(), "clientId": client}),
    );
    ui.until("the removal", |app| app.revoked);
    assert!(ui.app().api.is_none());
    assert!(ui.tree().contains("Access was removed"));
    ui.audit();
    ui.snap("connection-revoked-address");
    // The dead token isn't offered again.
    assert!(!ui.shows("button", "Forget saved token"));

    // The next launch finds that the server refuses the saved token. It's kept,
    // because another server could be answering, until the person lets it go.
    relaunch(&mut ui);
    ui.until("the dead token", |app| {
        app.features.connection.setup.problem.is_some()
    });
    let secrets = ui.app().secrets.clone();
    assert!(secrets.load(TOKEN).unwrap().is_some());
    press(&mut ui, "button", "Forget saved token");
    ui.until("the wipe", move |_| secrets.load(TOKEN).unwrap().is_none());
    assert_private(&mut ui, &token);
    let owner = ui.server.token.clone();
    fill_secret(&mut ui, "Token", &owner);
    press(&mut ui, "button", "Connect");
    ui.until("new access", |app| app.live && !app.revoked);
}

/// Give the shared lists what their owners would load.
fn share(ui: &mut Ui) {
    let projects: Projects = serde_json::from_value(ui.call("project.list", json!({}))).unwrap();
    let accounts: Accounts = serde_json::from_value(ui.call("account.list", json!({}))).unwrap();
    ui.act(move |app| {
        app.shared.projects = projects.projects;
        app.shared.accounts = accounts.accounts;
    });
}

fn shown_token(ui: &mut Ui) -> (String, String) {
    ui.until_shown("button", "Copy token");
    let board = clipboard::memory();
    ui.rt().use_clipboard(&board);
    press(ui, "button", "Copy token");
    ui.settle();
    let token = board.text().unwrap().to_string();
    let shown = state(ui).tokens.shown_client().unwrap();
    (shown, token)
}

#[test]
fn a_narrow_token_is_shown_once_works_and_is_revoked() {
    let mut ui = Ui::start();
    let project = ui.project("A project with quite a long name to fit");
    share(&mut ui);
    settings(&mut ui, "Tokens");
    ui.snap("connection-tokens");
    ui.audit();
    assert!(ui.tree().contains("Choose at least one permission"));
    press(&mut ui, "checkbox", "Read");
    press(&mut ui, "checkbox", "Terminal");
    assert!(ui.tree().contains("Choose one project"));
    press(&mut ui, "combobox", "Project");
    ui.snap("connection-tokens-project");
    ui.press("option", "A project with quite a long name to fit");
    assert!(ui.tree().contains("may run any command as you"));
    press(&mut ui, "checkbox", "Let this client run any command as me");
    ui.snap("connection-tokens-terminal");
    ui.audit();
    press(&mut ui, "button", "Issue token");
    ui.until_shown("button", "Copy token");
    ui.snap("connection-token-shown");
    ui.audit();
    let (client, token) = shown_token(&mut ui);
    assert_private(&mut ui, &token);
    press(&mut ui, "button", "Show");
    assert_private(&mut ui, &token);
    ui.snap("connection-token-revealed");
    press(&mut ui, "button", "Done");
    assert!(state(&mut ui).tokens.shown_client().is_none());
    assert_private(&mut ui, &token);

    // The token holds exactly what was chosen.
    let url = ui.server.url.clone();
    let net = tokio::runtime::Runtime::new().unwrap();
    let connect = |token: &str| {
        net.block_on(connect_direct(
            &url,
            Zeroizing::new(token.into()),
            None,
            None,
        ))
    };
    let grant = connect(&token).unwrap().grant.clone().unwrap();
    assert_eq!(
        (&grant.client_id, &grant.project_id),
        (&client, &Some(project))
    );
    assert_eq!(grant.scopes, ["read", "terminal"]);

    press(&mut ui, "button", &format!("Revoke client {client}"));
    press(&mut ui, "button", "Cancel");
    ui.snap("connection-tokens-list");
    ui.audit();
    assert!(connect(&token).is_ok());
    press(&mut ui, "button", &format!("Revoke client {client}"));
    press(&mut ui, "button", "Revoke");
    ui.until("the revocation", |app| {
        app.features.connection.saved.clients.is_empty()
    });
    assert!(connect(&token).err().unwrap().revoked());
    assert!(ui.sent("client.issue") && ui.sent("client.revoke"));

    // An unknown ID is explained, and a pasted token is never sent.
    press(&mut ui, "button", "Close notice");
    ui.fill("Client ID", "no-such-client");
    press(&mut ui, "button", "Revoke client…");
    press(&mut ui, "button", "Revoke");
    ui.until("the unknown client", |app| {
        app.features.connection.tokens.revoke_failed()
    });
    assert!(ui.tree().contains("No client has this ID"));
    ui.act(|app| app.features.connection.tokens = super::tokens::Tokens::default());
    ui.fill("Client ID", &token);
    press(&mut ui, "button", "Revoke client…");
    assert!(ui.app().confirm.is_none());
    assert_private(&mut ui, &token);
}

#[test]
fn an_account_token_keeps_to_that_account() {
    let mut ui = Ui::start();
    ui.call(
        "account.save",
        json!({"requestId": fresh_id(), "name": "Work", "agent": "fake"}),
    );
    share(&mut ui);
    settings(&mut ui, "Tokens");
    press(&mut ui, "checkbox", "Read");
    press(&mut ui, "combobox", "Account");
    ui.press("option", "Work");
    press(&mut ui, "button", "Issue token");
    let (_, token) = shown_token(&mut ui);
    let account = ui.app().shared.accounts[0].account_id.clone();
    let url = ui.server.url.clone();
    let connected = ui
        .tokio
        .block_on(connect_direct(&url, Zeroizing::new(token), None, None));
    let grant = connected.unwrap().grant.clone().unwrap();
    assert_eq!((grant.project_id, grant.account_id), (None, Some(account)));
}

#[test]
fn a_token_lost_in_transit_is_recovered_with_the_same_request() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    settings(&mut ui, "Tokens");
    press(&mut ui, "checkbox", "Read");
    proxy.lose_replies(true);
    press(&mut ui, "button", "Issue token");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    let id = ui.app().unresolved[0].item.request_id.clone();
    ui.snap("connection-token-lost");
    proxy.lose_replies(false);
    press(&mut ui, "button", "Get that token");
    let (client, token) = shown_token(&mut ui);
    press(&mut ui, "button", "Done");
    assert!(ui.app().unresolved.is_empty());
    // The same request made one token, not two.
    let again = ui.call("client.issue", json!({"requestId": id, "scopes": ["read"], "allowHostShell": false, "projectId": null, "accountId": null}));
    assert_eq!(again["clientId"], client);
    assert_eq!(again["token"], token);
}

#[test]
fn the_inspector_lists_every_method_with_its_schema_and_permission() {
    let mut ui = Ui::start();
    settings(&mut ui, "API");
    ui.until("the live list", |app| {
        app.features.connection.server.methods.is_some()
    });
    let names: Vec<_> = {
        let api = ui.app().api.clone().unwrap();
        api.catalog.methods.iter().map(|m| m.name.clone()).collect()
    };
    let tree = ui.tree();
    for name in &names {
        assert!(tree.contains(&format!("\"{name}\"")), "{name}");
    }
    for name in METHODS.iter().filter(|name| **name != "events") {
        assert!(names.iter().any(|known| known == name), "{name}");
    }
    ui.snap("connection-api");
    ui.audit();
    ui.fill("Search methods", "turn.steer");
    press(&mut ui, "button", "turn.steer");
    ui.until("the schema", |app| {
        app.features.connection.inspector.described()
    });
    assert!(ui.tree().contains("inputSchema") || ui.tree().contains("requestId"));
    ui.snap("connection-api-schema");
    press(&mut ui, "radio", "Example");
    ui.audit();
    assert!(ui.sent("api.describe") && ui.sent("api.list") && ui.sent("client.current"));

    press(&mut ui, "radio", "Activity");
    assert!(ui.tree().contains("api.describe, OK"));
    ui.snap("connection-activity");
    ui.audit();
}

#[test]
fn a_narrow_token_sees_what_it_cannot_call() {
    let mut ui = Ui::with(Server::start(), |server| {
        Box::pin(server.scoped(&["read"], None))
    });
    settings(&mut ui, "API");
    ui.fill("Search methods", "client.issue");
    assert!(ui.tree().contains("Not allowed"));
    press(&mut ui, "radio", "Server");
    let tree = ui.tree();
    assert!(tree.contains("See conversations") && !tree.contains("Do everything"));
    press(&mut ui, "radio", "Tokens");
    assert!(!ui.shows("button", "Issue token") && !ui.shows("button", "Revoke client…"));
}

#[test]
fn verifying_confirms_the_server_and_notices_when_it_is_gone() {
    let mut ui = Ui::start();
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Verify again");
    ui.until("a verified server", |app| {
        app.features.connection.server.checked()
    });
    assert!(ui.sent("server.hello"));
    ui.server.stop();
    ui.until("the stream to drop", |app| !app.live);
    press(&mut ui, "button", "Verify again");
    ui.until("the failure", |app| {
        !app.features.connection.server.checked()
    });
    ui.snap("connection-lost");
    ui.audit();
    assert!(ui.shows("button", "Refresh now"));
}

#[test]
fn the_smallest_window_fits_every_tab() {
    let mut ui = Ui::start();
    ui.rt().set_viewport((760.0, 480.0), 2.0);
    for (tab, name) in Tab::ALL {
        settings(&mut ui, name);
        ui.snap(&format!("connection-small-{tab:?}"));
        ui.audit();
    }
}

#[test]
fn every_problem_reads_well_on_the_setup_screen() {
    use ServiceProblem as P;
    let mut ui = Ui::unconnected(Server::start());
    ui.act(|app: &mut App| app.features.connection.setup.page = Page::Mac);
    for problem in [
        P::Helper,
        P::Credentials,
        P::Occupied,
        P::Denied,
        P::Changed,
        P::Busy,
        P::Configuration,
        P::Incompatible,
    ] {
        ui.act(move |app| {
            app.features.connection.setup.problem =
                Some((problem.into(), super::problem::Doing::Connecting(Way::Mac)));
        });
        ui.snap(&format!("connection-problem-{problem:?}"));
        ui.audit();
    }
}

#[test]
fn a_lost_token_retried_from_the_shared_list_is_kept() {
    let server = Server::start();
    let net = tokio::runtime::Runtime::new().unwrap();
    let proxy = net.block_on(LossyProxy::start(&server));
    let (url, token) = (proxy.url.clone(), Zeroizing::new(server.token.clone()));
    let mut ui = Ui::with(server, move |server| {
        Box::pin(async move { connect_direct(&url, token, None, Some(server.dir.path())).await })
    });
    settings(&mut ui, "Tokens");
    press(&mut ui, "checkbox", "Read");
    proxy.lose_replies(true);
    press(&mut ui, "button", "Issue token");
    ui.until("the lost reply", |app| app.unresolved.len() == 1);
    let id = ui.app().unresolved[0].item.request_id.clone();
    proxy.lose_replies(false);
    press(&mut ui, "button", "Retry same request");
    ui.until_shown("button", "Copy token");
    let made = ui.call("client.issue", json!({"requestId": id, "scopes": ["read"], "allowHostShell": false, "projectId": null, "accountId": null}));
    let client = made["clientId"].as_str().unwrap().to_owned();
    let kept = ui
        .app()
        .features
        .connection
        .saved
        .clients
        .iter()
        .any(|c| c.client_id == client);
    let shown = ui.tree().contains(&client);
    assert!(kept && shown, "a working token nobody can revoke");
}

#[test]
fn installed_agents_are_offered_and_stay_off_until_added() {
    let mut ui = Ui::unconnected(Server::start());
    let disk = ui.server.dir.path().join("disk");
    let bin = disk.join("opt/homebrew/bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["codex", "gh"] {
        std::fs::copy("/usr/bin/true", bin.join(name)).unwrap();
    }
    let places = super::helper::Places::under(&disk);
    ui.act(move |app| app.features.connection.setup.places = places);
    choose_mac(&mut ui);
    assert!(ui.tree().contains("Found Codex and GitHub CLI"));
    ui.snap("connection-installed");
    ui.audit();
    let launch = |ui: &mut Ui| ui.app().features.connection.setup.fields.launch();
    assert_eq!(
        launch(&mut ui),
        lil_rune_core::Launch::default(),
        "nothing turns on by itself"
    );
    press(&mut ui, "button", "Add them");
    assert_eq!(launch(&mut ui).codex, Some(bin.join("codex")));
    assert_eq!(launch(&mut ui).gh, Some(bin.join("gh")));
    assert!(
        !launch(&mut ui).provider_network,
        "the network is asked for"
    );
    assert!(!ui.shows("button", "Add them"), "the offer is done");
    ui.audit();
    ui.snap("connection-installed-added");
}

#[test]
fn a_new_server_says_how_to_turn_on_an_agent() {
    let mut ui = Ui::unconnected(Server::start());
    let _running = start_mac(&mut ui);
    ui.act(|app| app.go(Route::Settings(Section::Accounts)));
    ui.until("the agents", |app| !app.shared.agents.is_empty());
    let words = "choose the agent’s program, turn on “Let agents use the network”";
    assert!(ui.tree().contains(words));
    ui.audit();
    ui.snap("connection-agents-off");
    press(&mut ui, "button", "Check Codex");
    ui.until_says("choose the program for Codex");
    ui.act(|app| app.go(Route::New));
    ui.settle();
    ui.until_says("choose the agent’s program");
    ui.audit();
    ui.snap("connection-new-agents-off");
}

/// A keychain that waits for a person before it saves.
#[derive(Default)]
struct Slow {
    inner: MemorySecrets,
    locked: AtomicBool,
    asked: AtomicBool,
}

impl SecretStore for Slow {
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.inner.load(key)
    }

    fn save(&self, key: &str, value: &[u8]) -> Result<(), Failure> {
        while self.locked.load(SeqCst) {
            self.asked.store(true, SeqCst);
            std::thread::sleep(Duration::from_millis(5));
        }
        self.inner.save(key, value)
    }

    fn delete(&self, key: &str) -> Result<(), Failure> {
        self.inner.delete(key)
    }
}

#[test]
fn a_slow_keychain_never_files_a_token_under_another_address() {
    let mut ui = Ui::unconnected(Server::start());
    let secrets = Arc::new(Slow::default());
    let store = secrets.clone();
    ui.act(move |app| app.secrets = store);
    let (first, token) = (ui.server.url.clone(), ui.server.token.clone());
    choose_address(&mut ui, &first, &token);
    press(&mut ui, "button", "Connect");
    ui.until("a live connection", |app| app.live);
    assert!(saved(&mut ui).token_kept);
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Disconnect…");
    press(&mut ui, "button", "Disconnect");

    // The next server is connected before the keychain takes its token.
    let second = Server::start();
    ui.until_shown("button", "Connect");
    let url = second.url.clone();
    ui.act(move |app| {
        let fields = &mut app.features.connection.setup.fields;
        fields.url = TextEdit::new(url);
        fields.device = TextEdit::default();
    });
    fill_secret(&mut ui, "Token", &second.token);
    secrets.locked.store(true, SeqCst);
    press(&mut ui, "button", "Connect");
    ui.until("the second server", |app| app.live);
    let waiting = secrets.clone();
    ui.until("the slow keychain", move |_| waiting.asked.load(SeqCst));
    ui.until("the choice on disk", |app| {
        app.features.connection.writer.idle()
    });
    let file = saved::read(&ui.app().data.clone()).unwrap().unwrap();
    assert_eq!((&file.url, file.token_kept), (&second.url, false));

    // Even if the file is wrong, neither server gets the other's token.
    let load = |address: &str| connect::load_token(&*secrets, address);
    assert!(load(&first).is_ok() && load(&second.url).is_err());

    // Forgetting it wins over the save still in progress.
    ui.act(connect::forget_token);
    secrets.locked.store(false, SeqCst);
    let store = secrets.clone();
    ui.until("the end", move |app| {
        app.features.connection.keeping == 0 && store.load(TOKEN).unwrap().is_none()
    });
    assert!(!saved(&mut ui).token_kept);
}

/// The server on this Mac restarts under a draft, first with the same options
/// and then with others.
#[test]
fn a_restart_with_other_options_says_so_and_offers_a_way_back() {
    let mut ui = Ui::unconnected(Server::start());
    choose_mac(&mut ui);
    press(&mut ui, "button", "Server options");
    press(&mut ui, "checkbox", "Let agents use the network");
    press(&mut ui, "button", "Start server");
    ui.until("a live managed server", |app| app.live);
    let running = Running::of(&mut ui);
    let chosen = lil_rune_core::Launch {
        provider_network: true,
        ..Default::default()
    };
    let data = ui.app().data.clone();
    ui.until_shown("textbox", "Message");
    ui.fill("Message", "half a thought");
    let first = running.1.clone();
    let start = |ui: &mut Ui, launch: lil_rune_core::Launch| running.again(ui, launch, &data);
    // On a busy Mac the answer can come late. The gap shows it stopped.
    ui.tokio.block_on(running.0.stop(&first)).ok();
    ui.until("the gap", |app| !app.live);
    let second = start(&mut ui, chosen.clone());
    ui.until("the new run", move |app| {
        app.live && app.api.as_ref().unwrap().endpoint().unwrap().instance_id == second.instance_id
    });
    ui.until_shown("textbox", "Message");
    ui.until_says("half a thought");

    let second = ui.app().api.as_ref().unwrap().endpoint().unwrap().clone();
    ui.tokio.block_on(running.0.stop(&second)).unwrap();
    ui.until("the gap", |app| !app.live);
    let third = start(&mut ui, lil_rune_core::Launch::default());
    ui.until("a problem", |app| {
        app.features.connection.setup.problem.is_some()
    });
    ui.until_says("Not connected: The server is running with other options");
    assert!(!ui.tree().contains("Reconnecting"));
    ui.audit();
    ui.snap("connection-stuck");

    // Nothing tries again by itself, so there's a button.
    ui.tokio.block_on(running.0.stop(&third)).unwrap();
    let fourth = start(&mut ui, chosen);
    // Someone who let go of focus isn't put in the message box.
    ui.let_go();
    ui.click("button", "Reconnect");
    ui.until("the way back", |app| app.live);
    ui.until_says("half a thought");
    ui.pause();
    assert_eq!(ui.focused(), "");
    ui.tokio.block_on(running.0.stop(&fourth)).unwrap();
}

struct Denied(MemorySecrets);

impl SecretStore for Denied {
    fn load(&self, key: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Failure> {
        self.0.load(key)
    }
    fn save(&self, _: &str, _: &[u8]) -> Result<(), Failure> {
        Err(lil_rune_core::ServiceProblem::Credentials.into())
    }
    fn delete(&self, key: &str) -> Result<(), Failure> {
        self.0.delete(key)
    }
}

#[test]
fn reconnecting_without_a_saved_token_says_what_to_do() {
    let mut ui = Ui::unconnected(Server::start());
    ui.act(|app| app.secrets = Arc::new(Denied(MemorySecrets::default())));
    let (url, token) = (ui.server.url.clone(), ui.server.token.clone());
    choose_address(&mut ui, &url, &token);
    press(&mut ui, "button", "Connect");
    ui.until("a live connection", |app| app.live);
    ui.until("the refusal", |app| app.features.connection.keeping == 0);
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Reconnect…");
    press(&mut ui, "button", "Reconnect");
    ui.until_says("Disconnect, then connect again and enter it.");
    ui.snap("connection-token-not-saved");
}

#[test]
fn a_client_revoked_by_a_retry_leaves_the_list() {
    use crate::recovery::{LOSE_REPLY, PASS, through};
    let (mut ui, relay) = through();
    settings(&mut ui, "Tokens");
    press(&mut ui, "checkbox", "Read");
    press(&mut ui, "button", "Issue token");
    let (client, _) = shown_token(&mut ui);
    press(&mut ui, "button", "Done");
    press(&mut ui, "button", &format!("Revoke client {client}"));
    relay.set(LOSE_REPLY);
    press(&mut ui, "button", "Revoke");
    ui.until("the loss", |app| app.unresolved.len() == 1);
    relay.set(PASS);
    let id = ui.app().unresolved[0].item.request_id.clone();
    ui.rt().click(&format!("retry-{id}"));
    ui.until("the receipt", |app| app.unresolved.is_empty());
    assert!(state(&mut ui).saved.clients.is_empty(), "{}", ui.tree());
    assert!(!ui.shows("label", "Not confirmed"), "{}", ui.tree());
}

/// The managed server can restart in the middle of a sentence.
#[test]
fn a_restart_leaves_the_person_in_their_conversation() {
    let mut ui = Ui::unconnected(Server::start());
    let running = start_mac(&mut ui);
    let data = ui.app().data.clone();
    ui.until("the drafts", crate::features::composer::ready);
    ui.fill("Message", "hello");
    ui.press("button", "Start");
    ui.until("the conversation", |app| app.thread_id().is_some());
    let id = ui.app().thread_id().unwrap().to_owned();
    ui.until_shown("button", "Copy answer");
    ui.fill("Message", "Do not delete ");
    ui.rt().focus_by_role("textbox", "Message");
    ui.settle();
    ui.tokio.block_on(running.0.stop(&running.1)).ok();
    ui.until("the gap", |app| !app.live);
    let second = running.again(&ui, lil_rune_core::Launch::default(), &data);
    let run = second.instance_id.clone();
    ui.until("the new run", move |app| {
        let api = app.api.as_ref().filter(|_| app.live);
        api.is_some_and(|api| api.endpoint().unwrap().instance_id == run)
    });
    ui.until_focused("Message");
    assert_eq!(ui.app().thread_id(), Some(id.as_str()));
    for letter in "the backups".chars() {
        ui.key(rune::Key::Text(letter.into()));
    }
    let words = crate::features::composer::words(ui.app(), &id);
    assert_eq!(words, "Do not delete the backups");
    ui.tokio.block_on(running.0.stop(&second)).ok();
}

#[test]
fn every_method_is_in_sight_when_it_has_focus() {
    let mut ui = Ui::start();
    settings(&mut ui, "API");
    ui.until("the live list", |app| {
        app.features.connection.server.methods.is_some()
    });
    for (width, height) in [(900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.act(|app| app.notices.clear());
        ui.tabs_in_sight();
    }
    // The details open beside the row, which stays put.
    for name in ["account.list", "project.list", "thread.list"] {
        press(&mut ui, "button", name);
        ui.until("the schema", |app| {
            app.features.connection.inspector.described()
        });
        ui.rt().focus_by_role("button", name);
        ui.settle();
        assert!(ui.in_sight() > 0.9, "{name}");
    }
    ui.snap("connection-api-open-small");
}

#[test]
fn a_link_to_the_connection_page_lands_on_it() {
    let mut ui = Ui::start();
    ui.act(|app| app.go(Route::Settings(Section::Devices)));
    ui.press("button", "Connection settings");
    ui.until_focused("Connection");
}

#[test]
fn the_server_page_says_its_state_beside_the_button() {
    let mut ui = Ui::start();
    settings(&mut ui, "Server");
    ui.server.stop();
    ui.until("the stream to drop", |app| !app.live);
    for (width, height) in [(1240.0, 800.0), (900.0, 540.0), (760.0, 480.0)] {
        ui.resize(width, height);
        ui.until_shown("button", "Refresh now");
        for _ in 0..40 {
            ui.rt().frame(1.0 / 60.0);
        }
        let tree: serde_json::Value = serde_json::from_str(&ui.tree()).unwrap();
        let words = place(&tree, "Reconnecting. What you see may be out of date.").unwrap();
        let button = place(&tree, "Refresh now").unwrap();
        assert!(words[0] + words[2] <= button[0], "{words:?} {button:?}");
        // One line needs about 290 points, and more lines must show the rest.
        assert!(words[2] > 280.0 || words[3] > 30.0, "{words:?}");
        ui.snap(&format!("connection-stale-{width}"));
    }
}

/// The innermost part of the page with this name.
fn place(node: &serde_json::Value, name: &str) -> Option<[f64; 4]> {
    let inner = node["children"].as_array().into_iter().flatten();
    inner
        .filter_map(|child| place(child, name))
        .next_back()
        .or_else(|| {
            (node["name"] == name).then(|| serde_json::from_value(node["bounds"].clone()).unwrap())
        })
}

#[test]
fn a_restart_gives_focus_back() {
    let mut ui = Ui::start();
    let project = ui.project("shop");
    ui.act(|app| app.go(Route::New));
    ui.until_shown("combobox", "Project");
    ui.press("combobox", "Project");
    ui.press("option", "shop");
    ui.fill("Message", "hello");
    ui.press("button", "Start");
    ui.until_shown("button", "Copy answer");
    let _ = project;
    for (pane, field) in [
        (crate::Pane::Files, "Search in files"),
        (crate::Pane::Agents, "Search conversations"),
        (crate::Pane::Agents, "Message"),
    ] {
        ui.act(move |app| app.show_pane(pane));
        ui.until_shown("textbox", field);
        ui.rt().focus_by_role("textbox", field);
        ui.settle();
        ui.type_out("one ");
        ui.come_back();
        ui.until_focused(field);
        ui.type_out("two");
        assert_eq!(ui.focused(), field);
        assert!(ui.tree().contains("one two"), "{field}: {}", ui.tree());
        ui.until("the stream", |app| app.live);
    }
}

/// What was open closes, so focus goes to what opens it.
#[test]
fn a_restart_goes_back_to_what_opens_a_closed_part() {
    let mut ui = Ui::start();
    let project = ui.project("shop");
    let made = ui.call(
        "thread.start",
        json!({"requestId": fresh_id(), "agent": "fake", "access": "none",
            "projectId": project, "prompt": "wait"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.call(
        "queue.add",
        json!({"requestId": fresh_id(), "threadId": id, "turnId": made["turnId"], "prompt": "next"}),
    );
    ui.act(|app| app.go(Route::New));
    for (role, name) in [
        ("combobox", "Agent"),
        ("button", "Organize conversations"),
        ("button", "Edit prompt 1"),
    ] {
        if name == "Edit prompt 1" {
            let id = id.clone();
            ui.act(move |app| app.open_thread(id));
        }
        ui.until_shown(role, name);
        ui.space(role, name);
        ui.settle();
        assert_ne!(ui.focused(), name);
        ui.come_back();
        ui.until_focused(name);
        ui.until("the stream", |app| app.live);
    }
    // These sit deeper in the page, and one of them below what's in sight.
    let made = ui.call(
        "thread.start",
        json!({"requestId": fresh_id(), "agent": "fake", "access": "none",
            "projectId": project, "prompt": "hello"}),
    );
    let id = made["threadId"].as_str().unwrap().to_owned();
    ui.act(move |app| app.open_thread(id));
    ui.until_shown("button", "Copy answer");
    ui.until_shown("combobox", "Access");
    ui.space("combobox", "Access");
    ui.settle();
    ui.come_back();
    ui.until_focused("Access");
    ui.until("the stream", |app| app.live);
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
    ui.space("button", "Stop trusting shop");
    ui.until("the question", |app| app.confirm.is_some());
    ui.come_back();
    assert!(ui.app().confirm.is_none());
    let mut notices = ui.app().notices.iter();
    assert!(notices.any(|notice| notice.text.ends_with("Nothing was done.")));
}

#[test]
fn a_restart_keeps_what_has_focus_in_sight() {
    let mut ui = Ui::start();
    ui.project("shop");
    ui.act(|app| app.go(Route::Settings(Section::Tasks)));
    ui.space("switch", "Run tasks on this computer");
    ui.press("button", "Turn on tasks");
    ui.resize(900.0, 540.0);
    ui.press("button", "New task");
    ui.until_shown("button", "Create task");
    ui.rt().focus_by_role("spinbutton", "Hour");
    ui.settle();
    ui.come_back();
    ui.until_focused("Hour");
    for _ in 0..60 {
        ui.settle();
        ui.rt().frame(1.0 / 60.0);
    }
    assert!(ui.in_sight() > 0.9, "{}", ui.in_sight());
}

/// Someone who went on elsewhere stays there.
#[test]
fn a_restart_never_takes_focus_from_elsewhere() {
    let mut ui = Ui::start();
    ui.project("shop");
    ui.act(|app| app.go(Route::Settings(Section::Projects)));
    ui.press("button", "Add project");
    ui.rt().focus_by_role("textbox", "Folder path");
    ui.settle();
    ui.type_out("/tmp/");
    ui.come_back();
    ui.until_focused("Folder path");
    ui.type_out("x");
    assert!(ui.tree().contains("/tmp/x"), "{}", ui.tree());
}

#[test]
fn a_saved_token_survives_another_server_at_its_address() {
    use std::io::{Read, Write};
    let mut ui = Ui::unconnected(Server::start());
    let (_, token) = issue_directly(&ui, &["read"]);
    let other = Server::start();
    let target = std::sync::Arc::new(std::sync::Mutex::new(ui.server.url.clone()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let now = target.clone();
    std::thread::spawn(move || {
        for app in listener.incoming().flatten() {
            let to = now.lock().unwrap().trim_start_matches("http://").to_owned();
            let Ok(server) = std::net::TcpStream::connect(to) else {
                continue;
            };
            for (mut a, mut b) in [
                (app.try_clone().unwrap(), server.try_clone().unwrap()),
                (server, app),
            ] {
                std::thread::spawn(move || {
                    let mut buffer = [0; 65536];
                    while let Ok(count @ 1..) = a.read(&mut buffer) {
                        if b.write_all(&buffer[..count]).is_err() {
                            break;
                        }
                    }
                    b.shutdown(std::net::Shutdown::Both).ok();
                });
            }
        }
    });
    choose_address(&mut ui, &url, &token);
    press(&mut ui, "button", "Connect");
    ui.until("a live connection", |app| app.live);
    let secrets = ui.app().secrets.clone();
    ui.until("kept", |app| app.features.connection.saved.token_kept);
    *target.lock().unwrap() = other.url.clone();
    relaunch(&mut ui);
    assert!(refused(&mut ui).revoked());
    assert!(ui.tree().contains("another server may be answering here"));
    ui.until("the choice on disk", |app| {
        app.features.connection.writer.idle()
    });
    assert!(secrets.load(TOKEN).unwrap().is_some());
    // It isn't sent again without a press, even to the right server.
    *target.lock().unwrap() = ui.server.url.clone();
    relaunch(&mut ui);
    ui.until_shown("button", "Forget saved token");
    ui.settle();
    assert!(ui.app().api.is_none());
    press(&mut ui, "button", "Connect");
    ui.until("the first server", |app| app.live);
}

#[test]
fn long_lists_in_the_inspector_scroll_by_keyboard() {
    let mut ui = Ui::start();
    settings(&mut ui, "API");
    ui.until("the live list", |app| {
        app.features.connection.server.methods.is_some()
    });
    ui.fill("Search methods", "thread.start");
    press(&mut ui, "button", "thread.start");
    ui.until("the schema", |app| {
        app.features.connection.inspector.described()
    });
    assert!(ui.tab_reaches("for thread.start"), "{}", ui.focused());
    ui.key(rune::Key::PageDown);
    assert!(ui.scrolled("schema-thread.start-0") > 50.0);
    ui.snap("connection-schema-focus");
    let api = ui.app().api.clone().unwrap();
    for _ in 0..40 {
        let read = api.read(
            methods::CLIENT_CURRENT,
            &lil_rune_core::protocol::Empty {},
            None,
        );
        ui.tokio.block_on(read).unwrap();
    }
    press(&mut ui, "radio", "Activity");
    ui.settle();
    assert!(ui.tab_reaches("Activity"));
    ui.key(rune::Key::End);
    assert!(ui.scrolled("activity-scroll") > 50.0);
    ui.audit();
}

/// Ends the server of this test's own profile, found by its open database.
struct End(std::path::PathBuf);

impl Drop for End {
    fn drop(&mut self) {
        let users = std::process::Command::new("/usr/sbin/lsof")
            .arg("-t")
            .arg(&self.0)
            .output();
        for pid in users
            .iter()
            .flat_map(|found| found.stdout.split(|byte| *byte == b'\n'))
            .filter_map(|line| std::str::from_utf8(line).ok()?.parse::<u32>().ok())
            .filter(|pid| *pid != std::process::id())
        {
            std::process::Command::new("/bin/kill")
                .arg(pid.to_string())
                .status()
                .ok();
        }
    }
}

/// Start server, Cancel while it starts, then Start server again.
#[test]
fn a_server_this_app_started_can_be_stopped_after_a_cancel() {
    let mut ui = Ui::unconnected(Server::start());
    choose_mac(&mut ui);
    let database = ui.app().data.join("Server/state.sqlite");
    let _end = End(database.clone());
    assert!(!database.exists(), "nothing has run here before");
    press(&mut ui, "button", "Start server");
    let start = std::time::Instant::now();
    while !database.exists() {
        assert!(start.elapsed().as_secs() < 30, "it never began to start");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(ui.app().api.is_none());
    ui.rt().click("cancel-connect");
    ui.settle();
    assert!(ui.app().api.is_none(), "cancelled in time");

    // It goes on starting by itself.
    let start = std::time::Instant::now();
    loop {
        ui.until("a look", |app| app.features.connection.setup.busy.is_none());
        if matches!(state(&mut ui).setup.service, Some(ServiceState::Ready(_))) {
            break;
        }
        assert!(
            start.elapsed().as_secs() < 30,
            "the cancelled start left no server: {:?}",
            state(&mut ui).setup.service
        );
        std::thread::sleep(Duration::from_millis(100));
        ui.act(connect::check);
    }
    ui.act(connect::connect_mac);
    ui.until("the connection", |app| app.live);
    settings(&mut ui, "Server");
    let tree = ui.tree();
    assert!(
        connect::may_stop(ui.app())
            && !tree.contains("This app didn’t start the server")
            && !tree.contains("started elsewhere"),
        "only this app ever started it: may_stop {}, says didn’t start {}, says elsewhere {}",
        connect::may_stop(ui.app()),
        tree.contains("This app didn’t start the server"),
        tree.contains("started elsewhere"),
    );
}

/// Retrying with new tokens could do something twice, so it isn't offered then.
#[test]
fn renewing_says_what_it_costs() {
    let mut ui = Ui::start();
    let cost = "Unconfirmed actions sent with the old tokens can’t be retried";
    ui.act(super::parts::ask_renew);
    assert!(!ui.tree().contains(cost));
    ui.press("button", "Cancel");
    let item = {
        let api = ui.app().api.clone().unwrap();
        let input = lil_rune_core::protocol::ConfigureTasks {
            request_id: lil_rune_core::fresh_id(),
            enabled: true,
        };
        let method = lil_rune_core::protocol::methods::TASK_CONFIGURE;
        let mut item = api.prepare(method, &input, None, "Turn on tasks").unwrap();
        item.authority = lil_rune_core::Authority::Reader;
        item
    };
    ui.act(move |app| {
        app.unresolved.push(crate::app::Unresolved {
            item,
            failure: Some(Failure::Unconfirmed),
            retrying: false,
        });
    });
    ui.act(super::parts::ask_renew);
    assert!(ui.tree().contains(cost));
}

/// The name of the first element with this role, as a screen reader says it.
fn named(ui: &mut Ui, role: &str) -> String {
    let update = ui.rt().accessibility_tree();
    let mut nodes = update.nodes.iter();
    let node = nodes.find(|(_, n)| format!("{:?}", n.role()).to_lowercase() == role);
    node.and_then(|(_, n)| n.label()).unwrap_or_default().into()
}

fn offered() -> Ui {
    let mut ui = Ui::unconnected(Server::start());
    let disk = ui.server.dir.path().join("disk");
    let bin = disk.join("opt/homebrew/bin");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["codex", "gh"] {
        std::fs::copy("/usr/bin/true", bin.join(name)).unwrap();
    }
    let places = crate::features::connection::helper::Places::under(&disk);
    ui.act(move |app| app.features.connection.setup.places = places);
    choose_mac(&mut ui);
    ui
}

#[test]
fn a_setup_problem_says_what_to_do() {
    let mut ui = Ui::unconnected(Server::start());
    choose_address(&mut ui, "http://127.0.0.1:9", "a-token-that-is-wrong");
    refused(&mut ui);
    let said = named(&mut ui, "alert");
    let tree = ui.tree();
    assert!(said.len() > 60, "alert says only {said:?}\n{tree}");
}

#[test]
fn forgetting_a_token_keeps_focus() {
    let mut ui = Ui::unconnected(Server::start());
    ui.act(|app| {
        app.features.connection.setup.page = Page::Address;
        app.features.connection.setup.fields.url = TextEdit::new("http://127.0.0.1:9");
        app.features.connection.saved.url = "http://127.0.0.1:9".into();
        app.features.connection.saved.token_kept = true;
    });
    ui.space("button", "Forget saved token");
    ui.pause();
    assert_ne!(ui.focused(), "", "focus is lost; said {:?}", ui.said());
}

#[test]
fn adding_found_tools_keeps_focus() {
    let mut ui = offered();
    ui.space("button", "Add them");
    ui.pause();
    assert_ne!(ui.focused(), "", "focus is lost; said {:?}", ui.said());
}

#[test]
fn using_the_included_program_keeps_focus() {
    let mut ui = offered();
    ui.space("button", "Use included");
    ui.until("the look", |app| {
        app.features.connection.setup.busy.is_none()
    });
    ui.pause();
    assert_ne!(ui.focused(), "", "focus is lost; said {:?}", ui.said());
}

#[test]
fn canceling_a_connection_keeps_focus() {
    let mut ui = Ui::unconnected(Server::start());
    // A listener that never answers.
    let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", quiet.local_addr().unwrap());
    choose_address(&mut ui, &url, "some-token");
    ui.space("button", "Connect");
    ui.until_focused("Cancel");
    ui.space("button", "Cancel");
    ui.pause();
    assert!(ui.shows("button", "Connect"));
    assert_ne!(ui.focused(), "", "focus is lost; said {:?}", ui.said());
}

#[test]
fn joining_with_its_options_keeps_focus() {
    let mut ui = Ui::unconnected(Server::start());
    let _running = start_mac(&mut ui);
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Disconnect…");
    press(&mut ui, "button", "Disconnect");
    ui.until("the running server", |app| {
        matches!(
            app.features.connection.setup.service,
            Some(ServiceState::Ready(_))
        )
    });
    press(&mut ui, "button", "Server options");
    press(&mut ui, "checkbox", "Let agents use the network");
    ui.space("button", "Connect");
    ui.until("the mismatch", |app| {
        app.features.connection.setup.problem.is_some()
    });
    ui.resize(760.0, 480.0);
    ui.pause();
    ui.snap("options-differ-small");
    ui.space("button", "Connect with its options");
    ui.rt().frame(1.0 / 60.0);
    let during = ui.focused();
    ui.until("the running server's options", |app| app.live);
    ui.pause();
    let then = ui.focused();
    assert!(
        !during.is_empty() && !then.is_empty(),
        "during {during:?}, then {then:?}"
    );
}

#[test]
fn a_failure_is_in_sight_in_the_smallest_window() {
    let mut ui = offered();
    ui.resize(760.0, 480.0);
    press(&mut ui, "button", "Server options");
    ui.fill("Codex path", "/no/such/codex");
    ui.space("button", "Start server");
    ui.until("the named option", |app| {
        app.features.connection.setup.problem.is_some()
    });
    ui.pause();
    ui.snap("failure-small");
    let name = named(&mut ui, "alert");
    let at = ui.rt().find_all_by_role("alert", &name)[0].rect;
    assert!(
        at[1] >= 0.0 && at[1] + at[3] <= 480.0,
        "alert {name:?} at {at:?}, focus {:?}",
        ui.focused()
    );
}

#[test]
fn a_failure_is_in_sight_at_the_usual_size() {
    let mut ui = offered();
    press(&mut ui, "button", "Server options");
    ui.fill("GitHub CLI path", "/no/such/gh");
    ui.space("button", "Start server");
    ui.until("the named option", |app| {
        app.features.connection.setup.problem.is_some()
    });
    ui.pause();
    ui.snap("failure-usual");
    let name = named(&mut ui, "alert");
    let at = ui.rt().find_all_by_role("alert", &name)[0].rect;
    assert!(
        at[1] >= 0.0 && at[1] + at[3] <= 800.0,
        "alert {name:?} at {at:?}"
    );
}

#[test]
fn canceling_a_reconnection_keeps_focus() {
    let mut ui = Ui::unconnected(Server::start());
    let _running = start_mac(&mut ui);
    settings(&mut ui, "Server");
    // As it stands while an attempt is on its way.
    ui.act(|app| app.features.connection.setup.busy = Some(connect::Busy::Connecting));
    ui.space("button", "Cancel");
    ui.pause();
    assert!(ui.shows("button", "Reconnect…"));
    assert_ne!(ui.focused(), "", "focus is lost");
}

/// The server is already gone when the person asks to stop it. The next
/// launch mustn't start it again.
#[test]
fn stopping_a_server_that_is_gone_keeps_it_stopped() {
    let mut ui = Ui::unconnected(Server::start());
    let running = start_mac(&mut ui);
    assert!(saved(&mut ui).reconnect);
    ui.tokio.block_on(running.0.stop(&running.1)).unwrap();
    settings(&mut ui, "Server");
    press(&mut ui, "button", "Stop server…");
    press(&mut ui, "button", "Stop server");
    ui.until("an answer", |app| {
        let setup = &app.features.connection.setup;
        setup.busy.is_none() && (setup.problem.is_some() || app.api.is_none())
    });
    relaunch(&mut ui);
    ui.until("the launch", |app| {
        app.features.connection.setup.busy.is_none()
            && (app.live || app.features.connection.setup.service.is_some())
    });
    let live = ui.app().live;
    let service = state(&mut ui).setup.service.clone();
    let _again = live.then(|| Running::of(&mut ui));
    assert!(!live, "it started again: {service:?}");
}

/// A token's project can be told from another with its name.
#[test]
fn projects_that_share_a_name_differ_in_the_token_form() {
    let mut ui = Ui::start();
    ui.twins();
    share(&mut ui);
    settings(&mut ui, "Tokens");
    press(&mut ui, "checkbox", "Read");
    press(&mut ui, "combobox", "Project");
    ui.pause();
    ui.snap("token-projects");
    ui.distinct();
}
