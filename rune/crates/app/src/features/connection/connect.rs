//! Making, dropping and remembering the connection. One attempt at a time.

use super::{
    helper::{self, Found},
    problem::Doing,
    saved::{self, Saved, TOKEN, Way},
};
use crate::{App, Route, Section, app::Back};
use lil_rune_core::{
    Api, Failure, Launch, Profile, SecretStore, ServiceProblem, ServiceState, connect_direct,
    connect_managed,
};
use rune::{SecretInput, TextEdit};
use std::{path::PathBuf, sync::Arc};
use tokio::task::{AbortHandle, spawn_blocking};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Choice,
    Mac,
    Address,
}

impl From<Way> for Page {
    fn from(way: Way) -> Self {
        match way {
            Way::Mac => Self::Mac,
            Way::Address => Self::Address,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    /// Reading how the person last connected.
    Opening,
    /// Looking at the local server without changing it.
    Checking,
    Connecting,
    Stopping,
}

#[derive(Default)]
pub struct Fields {
    pub url: TextEdit,
    pub token: SecretInput,
    pub device: TextEdit,
    /// In the order of [`helper::tools`].
    pub tools: [TextEdit; 6],
    pub peer: TextEdit,
    pub network: bool,
}

/// The setup screen and the attempt in progress. Outlives a connection.
#[derive(Default)]
pub struct Setup {
    pub page: Page,
    pub busy: Option<Busy>,
    pub problem: Option<(Failure, Doing)>,
    /// A field that has to be filled in first, and why. Shown while it's empty.
    pub missing: Option<(&'static str, &'static str)>,
    pub fields: Fields,
    pub found: Option<Found>,
    /// Where to look for agents and tools, and which are there. In the order
    /// of [`helper::tools`].
    pub places: helper::Places,
    pub installed: [Option<PathBuf>; 6],
    pub service: Option<ServiceState>,
    pub options_open: bool,
    work: Option<AbortHandle>,
    attempt: u64,
    /// The server moved, so nobody pressed anything for this attempt.
    alone: bool,
}

fn words(edit: &TextEdit) -> Option<String> {
    let words = edit.text.trim();
    (!words.is_empty()).then(|| words.to_owned())
}

impl Fields {
    pub fn launch(&self) -> Launch {
        let path = |index: usize| words(&self.tools[index]).map(PathBuf::from);
        Launch {
            codex: path(0),
            claude: path(1),
            opencode: path(2),
            gemini: path(3),
            antigravity: path(4),
            gh: path(5),
            provider_network: self.network,
            peer_bind: words(&self.peer),
        }
    }

    fn fill(&mut self, saved: &Saved) {
        self.url = TextEdit::new(saved.url.clone());
        self.device = TextEdit::new(saved.device_id.clone().unwrap_or_default());
        for (field, (_, path)) in self.tools.iter_mut().zip(helper::tools(&saved.launch)) {
            let path = path.as_ref().map(|path| path.to_string_lossy());
            *field = TextEdit::new(path.unwrap_or_default());
        }
        self.peer = TextEdit::new(saved.launch.peer_bind.clone().unwrap_or_default());
        self.network = saved.launch.provider_network;
    }

    pub fn address(&self) -> String {
        self.url.text.trim().trim_end_matches('/').to_owned()
    }
}

fn setup(app: &mut App) -> &mut Setup {
    &mut app.features.connection.setup
}

/// Start the one attempt. A newer one replaces it and drops its answer.
fn begin<T: Send + 'static>(
    app: &mut App,
    busy: Busy,
    work: impl Future<Output = T> + Send + 'static,
    done: impl FnOnce(&mut App, T) + Send + 'static,
) {
    cancel(app);
    let state = setup(app);
    let attempt = state.attempt;
    state.busy = Some(busy);
    state.alone = false;
    state.problem = None;
    state.missing = None;
    let handle = app.link.run(work, move |app, output| {
        let state = setup(app);
        if state.attempt == attempt {
            state.busy = None;
            state.work = None;
            done(app, output);
        }
    });
    setup(app).work = Some(handle);
}

pub fn cancel(app: &mut App) {
    let state = setup(app);
    state.attempt += 1;
    state.busy = None;
    if let Some(work) = state.work.take() {
        work.abort();
    }
}

/// Keep the current choice in its private file.
pub fn save(app: &mut App) {
    let data = app.data.clone();
    let state = &mut app.features.connection;
    let work = state.writer.save(data, state.saved.clone());
    app.link.run(work, |app, ok| {
        if !ok {
            app.notify("Couldn’t save how you connect. You may need to set it up again next time.");
        }
    });
}

/// Files and credentials block, so both stay off the async workers.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> Result<T, Failure> {
    spawn_blocking(work)
        .await
        .unwrap_or(Err(Failure::Unconfirmed))
}

fn folder(data: &std::path::Path) -> Result<PathBuf, Failure> {
    saved::folder(data)
        .map_err(|_| Failure::Invalid("Can’t create this app’s private data folder.".into()))
}

// This computer

/// The program and profile for the managed server.
struct Local {
    data: PathBuf,
    found: Found,
    profile: Profile,
}

async fn local(
    data: PathBuf,
    picked: Option<PathBuf>,
    secrets: Arc<dyn SecretStore>,
) -> Result<Local, Failure> {
    blocking(move || {
        let found = helper::locate(picked.as_deref())?;
        let data = folder(&data)?;
        let profile = Profile::new(data.join("Server"), found.helper(), secrets);
        Ok(Local {
            data,
            found,
            profile,
        })
    })
    .await
}

fn here(app: &App) -> impl Future<Output = Result<Local, Failure>> + Send + 'static {
    let picked = app.features.connection.saved.helper.clone();
    local(app.data.clone(), picked, app.secrets.clone())
}

/// Look for the program and a running server. This never starts one.
pub fn check(app: &mut App) {
    let here = here(app);
    let places = setup(app).places.clone();
    let work = async move {
        let installed = blocking(move || Ok(places.installed())).await;
        let (found, service) = match here.await {
            Ok(local) => (Some(local.found), local.profile.discover_settled().await),
            Err(failure) => (None, Err(failure)),
        };
        (installed.unwrap_or_default(), found, service)
    };
    begin(
        app,
        Busy::Checking,
        work,
        |app, (installed, found, service)| {
            let state = setup(app);
            state.installed = installed;
            state.found = found;
            match service {
                Ok(ServiceState::Occupied) => {
                    state.service = Some(ServiceState::Occupied);
                    state.problem =
                        Some((ServiceProblem::Occupied.into(), Doing::Connecting(Way::Mac)));
                    show_problem(app);
                }
                Ok(service) => state.service = Some(service),
                Err(failure) => {
                    state.service = None;
                    state.problem = Some((failure, Doing::Connecting(Way::Mac)));
                    show_problem(app);
                }
            }
        },
    );
}

/// Bring the problem into view, unless someone may be typing in the options.
fn show_problem(app: &mut App) {
    if !setup(app).options_open {
        app.reveal = Some("problem".into());
    }
}

/// Fill in the tools found on this computer, except where a path is typed.
/// They still only start with the server.
pub fn use_installed(app: &mut App) {
    let state = setup(app);
    for (field, path) in state.fields.tools.iter_mut().zip(&state.installed) {
        if let Some(path) = path
            && field.text.trim().is_empty()
        {
            *field = TextEdit::new(path.to_string_lossy());
        }
    }
    state.options_open = true;
}

/// Start this app's own server or join the one that's running.
pub fn connect_mac(app: &mut App) {
    let launch = setup(app).fields.launch();
    let saved = &app.features.connection.saved;
    // Joining with other options was a choice about these options only.
    let any_options = saved.any_options && saved.launch == launch;
    let generation = saved.generation;
    let here = here(app);
    let wanted = launch.clone();
    let work = async move {
        let local = here.await.map_err(|failure| (failure, None))?;
        let options = wanted.clone();
        let result = async {
            blocking(move || helper::check(&options)).await?;
            let connect =
                |launch| connect_managed(local.profile.clone(), launch, &local.data, generation);
            match connect(wanted).await {
                Err(Failure::Service(ServiceProblem::Configuration)) if any_options => {
                    connect(Launch::default()).await
                }
                other => other,
            }
        };
        match result.await {
            Ok(api) => Ok((api, local.found)),
            Err(failure) => {
                // Show what's there now, so the next step is based on it.
                let service = local.profile.discover().await.ok();
                Err((failure, Some((local.found, service))))
            }
        }
    };
    begin(
        app,
        Busy::Connecting,
        work,
        move |app, result| match result {
            Ok((api, found)) => {
                setup(app).found = Some(found);
                let device = api.device_id().to_owned();
                with_leave(app, &device, "start-server", move |app| {
                    let saved = &mut app.features.connection.saved;
                    saved.launch = launch;
                    saved.any_options = any_options;
                    arrived(app, api, Way::Mac);
                });
            }
            Err((failure, seen)) => {
                let state = setup(app);
                if let Some((found, service)) = seen {
                    state.found = Some(found);
                    state.service = service;
                }
                state.problem = Some((failure, Doing::Connecting(Way::Mac)));
                app.follow = Some(("start-server".into(), &["cancel-connect"]));
            }
        },
    );
}

/// Connect to the running server and leave its options as they are.
pub fn join_running(app: &mut App) {
    let launch = setup(app).fields.launch();
    let saved = &mut app.features.connection.saved;
    saved.launch = launch;
    saved.any_options = true;
    // The button that was pressed goes away with the problem.
    let next = if app.api.is_some() {
        "cancel-reconnect"
    } else {
        "cancel-connect"
    };
    app.focus = Some(next.into());
    connect_mac(app);
}

/// Ask for a new set of narrow tokens. Only a person's confirmation gets here.
pub fn renew(app: &mut App) {
    let saved = &mut app.features.connection.saved;
    saved.generation = saved.generation.wrapping_add(1);
    save(app);
    connect_mac(app);
}

/// Whether this app started the exact server run it's connected to.
pub fn may_stop(app: &App) -> bool {
    let endpoint = app.api.as_ref().and_then(|api| api.endpoint());
    endpoint.is_some_and(|endpoint| endpoint.ours)
}

pub fn stop(app: &mut App) {
    let Some(api) = app.api.clone() else { return };
    let (Some(profile), Some(endpoint)) = (api.profile().cloned(), api.endpoint().cloned()) else {
        return;
    };
    let work = async move { profile.stop(&endpoint).await };
    begin(app, Busy::Stopping, work, |app, result| match result {
        Ok(()) => {
            leave(app);
            app.notify("Server stopped");
        }
        Err(failure) => {
            if failure.uncertain() || matches!(failure, Failure::Offline) {
                // It stopped or may have, so the next launch mustn't start it.
                app.features.connection.saved.reconnect = false;
                save(app);
            }
            setup(app).problem = Some((failure, Doing::Stopping));
        }
    });
}

// A server by address

/// Whether a saved token belongs to the address in the form and may still work.
pub fn token_kept(app: &App) -> bool {
    let state = &app.features.connection;
    !app.revoked && state.saved.token_kept && state.saved.url == state.setup.fields.address()
}

pub fn connect_address(app: &mut App) {
    let kept = token_kept(app);
    let fields = &setup(app).fields;
    let (url, device) = (fields.address(), words(&fields.device));
    let typed = fields
        .token
        .expose_secret(|token| Zeroizing::new(token.trim().to_owned()));
    if url.is_empty() {
        return refuse(app, "url", "Enter the server’s address.");
    }
    if typed.is_empty() && !kept {
        return refuse(app, "token", "Enter the token for this server.");
    }
    let (data, secrets) = (app.data.clone(), app.secrets.clone());
    let (address, new) = (url.clone(), !typed.is_empty());
    let kept = kept && !new;
    let work = async move {
        let data = blocking(move || folder(&data)).await?;
        let token = if new {
            typed
        } else {
            let address = address.clone();
            blocking(move || load_token(&*secrets, &address)).await?
        };
        let api = connect_direct(&address, token.clone(), device.as_deref(), Some(&data)).await?;
        Ok::<_, Failure>((api, token))
    };
    begin(app, Busy::Connecting, work, move |app, result| {
        match result {
            Ok((api, token)) => {
                let device = api.device_id().to_owned();
                with_leave(app, &device, "connect", move |app| {
                    let saved = &mut app.features.connection.saved;
                    saved.url = url;
                    saved.device_id = Some(api.device_id().to_owned());
                    saved.token_kept = kept;
                    let fields = &mut setup(app).fields;
                    fields.token.clear();
                    fields.device = TextEdit::new(api.device_id());
                    arrived(app, api, Way::Address);
                    if new {
                        keep_token(app, token);
                    }
                });
            }
            Err(failure) => {
                if failure.revoked() {
                    setup(app).fields.token.clear();
                    if !new {
                        // Another server may be answering here, so the token
                        // stays until it's replaced or forgotten. It isn't sent
                        // again without a press.
                        app.features.connection.saved.reconnect = false;
                        save(app);
                    }
                }
                if !new && matches!(failure, Failure::Invalid(_)) {
                    // The keychain has nothing for this address after all.
                    app.features.connection.saved.token_kept = false;
                    save(app);
                    return refuse(app, "token", "Enter the token for this server.");
                }
                app.follow = Some(("connect".into(), &["cancel-connect"]));
                setup(app).problem = Some((failure, Doing::Connecting(Way::Address)));
            }
        }
    });
}

/// Say what's missing beside its field, and go there.
fn refuse(app: &mut App, field: &'static str, words: &'static str) {
    let connected = app.api.is_some();
    let state = setup(app);
    if connected {
        // These pages have no fields.
        let words = "The token isn’t saved here. Disconnect, then connect again and enter it.";
        let failure = Failure::Invalid(words.into());
        state.problem = Some((failure, Doing::Connecting(Way::Address)));
        return;
    }
    state.problem = None;
    state.missing = Some((field, words));
    app.focus = Some(field.into());
}

/// The saved token, if it was saved for this address. The file beside it can
/// disagree after a crash, and a token must never reach another server.
pub(super) fn load_token(
    secrets: &dyn SecretStore,
    address: &str,
) -> Result<Zeroizing<String>, Failure> {
    let bytes = secrets.load(TOKEN)?.unwrap_or_default();
    let entry = std::str::from_utf8(&bytes).ok();
    match entry.and_then(|entry| entry.split_once('\n')) {
        Some((owner, token)) if owner == address && !token.is_empty() => {
            Ok(Zeroizing::new(token.to_owned()))
        }
        _ => Err(Failure::Invalid("Enter the token for this server.".into())),
    }
}

/// Save the token of the server just connected to. The keychain can wait for
/// the person, so this never holds up the connection.
fn keep_token(app: &mut App, token: Zeroizing<String>) {
    let secrets = app.secrets.clone();
    let state = &mut app.features.connection;
    let url = state.saved.url.clone();
    let entry = Zeroizing::new(format!("{url}\n{}", *token));
    state.keeping += 1;
    let turn = state.keychain.turn() + 1;
    let work = state
        .keychain
        .change(move || secrets.save(TOKEN, entry.as_bytes()).is_ok());
    app.link.run(work, move |app, ok| {
        let state = &mut app.features.connection;
        state.keeping -= 1;
        // Replaced or forgotten meanwhile.
        if state.keychain.turn() != turn {
            return;
        }
        if ok {
            state.saved.token_kept = true;
            save(app);
        } else {
            app.notify("Couldn’t save the token. You’ll need to enter it again next time.");
        }
    });
}

/// Remove the saved token.
pub fn forget_token(app: &mut App) {
    let secrets = app.secrets.clone();
    let state = &mut app.features.connection;
    state.saved.token_kept = false;
    let work = state.keychain.change(move || secrets.delete(TOKEN).is_ok());
    app.link.run(work, |app, ok| {
        if !ok {
            app.notify("Couldn’t remove the saved token from your keychain.");
        }
    });
    save(app);
}

// Both

/// Go on to a server, after a warning if it's a different one and something
/// typed for the last one would be lost. Until then nothing is saved.
fn with_leave(app: &mut App, device: &str, button: &str, then: impl FnOnce(&mut App) + 'static) {
    let same = app.device.as_deref().is_none_or(|last| last == device);
    let Some(typed) = (!same).then(|| crate::features::unsaved(app)).flatten() else {
        return then(app);
    };
    // Where Cancel goes back to. The button that was pressed has changed.
    app.follow = Some((button.into(), &["cancel-connect"]));
    app.ask(crate::app::Confirm {
        title: "Connect to a different server?".into(),
        body: format!(
            "You’ll lose {typed}. That was for the last server and can’t come along. To keep it, cancel and connect to the last server again."
        ),
        action: "Connect anyway".into(),
        danger: true,
        run: Box::new(then),
    });
}

fn arrived(app: &mut App, api: Arc<Api>, way: Way) {
    let state = &mut app.features.connection;
    state.saved.way = Some(way);
    state.saved.reconnect = true;
    state.setup.page = way.into();
    state.setup.service = None;
    let alone = std::mem::take(&mut state.setup.alone);
    save(app);
    let setting_up = app.api.is_none();
    enter(app, api);
    // Focus that's nowhere may have been in a shell, or let go. What's typed
    // next mustn't go to an agent.
    if setting_up && !alone {
        app.follow = Some(("composer-text".into(), &["cancel-connect"]));
    }
}

/// Go on with a verified server. Coming back to the same one leaves the person
/// where they were, because a server can restart in the middle of a sentence.
pub fn enter(app: &mut App, api: Arc<Api>) {
    let (route, held) = (app.route.clone(), app.paneled());
    let same = app.device.as_deref() == Some(api.device_id());
    let open = app.api.is_some();
    let asked = app.confirm.as_ref().map(|ask| ask.title.clone());
    app.connected(api);
    if same || route == Route::Settings(Section::Connection) {
        app.go(route);
    }
    if same && open {
        app.held = held;
        app.back = Some(Back::default());
        if let Some(title) = asked {
            app.notify(format!(
                "The connection ended before you answered “{title}” Nothing was done."
            ));
        }
    }
}

/// The server moved. Follow it.
pub fn moved(app: &mut App) {
    reconnect(app);
    setup(app).alone = true;
}

/// The same with a server at hand.
#[cfg(test)]
pub fn followed(app: &mut App, api: Arc<Api>) {
    setup(app).alone = true;
    arrived(app, api, Way::Address);
}

/// Connect again the same way.
pub fn reconnect(app: &mut App) {
    match app.features.connection.saved.way {
        Some(Way::Mac) => connect_mac(app),
        Some(Way::Address) => connect_address(app),
        None => {}
    }
}

/// Let go of the server and stay disconnected on the next launch.
pub fn leave(app: &mut App) {
    cancel(app);
    let state = &mut app.features.connection;
    state.saved.reconnect = false;
    state.setup.problem = None;
    let page = state.saved.way.map_or(Page::Choice, Page::from);
    save(app);
    app.disconnect();
    app.features.hide();
    show(app, page);
}

/// Go to a page of the setup screen. A half-typed token doesn't follow.
pub fn show(app: &mut App, page: Page) {
    cancel(app);
    let state = setup(app);
    let from = std::mem::replace(&mut state.page, page);
    state.problem = None;
    state.missing = None;
    state.fields.token.clear();
    let first = match (page, from) {
        (Page::Mac, _) => "start-server",
        (Page::Address, _) => "url",
        (Page::Choice, Page::Address) => "use-address",
        (Page::Choice, _) => "use-mac",
    };
    app.focus = Some(first.into());
    if page == Page::Mac {
        check(app);
    }
}

/// Use this program instead of the included one, or go back to that.
pub fn pick_program(app: &mut App, path: Option<PathBuf>) {
    app.features.connection.saved.helper = path;
    save(app);
    check(app);
}

/// Continue the way the person left it. Nothing connects on the first launch
/// or after they disconnected.
pub fn launch(app: &mut App) {
    let data = app.data.clone();
    let work = async move { spawn_blocking(move || saved::read(&data)).await };
    begin(app, Busy::Opening, work, |app, result| {
        let saved = match result {
            Ok(Ok(Some(saved))) => saved,
            Ok(Ok(None)) => return,
            _ => {
                return app.notify("Couldn’t read how you last connected. Choose again.");
            }
        };
        let (way, again) = (saved.way, saved.reconnect);
        let state = &mut app.features.connection;
        state.setup.fields.fill(&saved);
        state.setup.options_open = saved.launch != Launch::default();
        state.saved = saved;
        let Some(way) = way else { return };
        state.setup.page = way.into();
        if again {
            reconnect(app);
        } else if way == Way::Mac {
            check(app);
        }
    });
}
