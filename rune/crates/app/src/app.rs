//! Shared state and the only paths to the server. Features keep their own
//! state in `features/<name>` and reach the server through [`App::read`],
//! [`App::load`] and [`App::send`].

use crate::{
    features::{self, FEATURES, accounts, composer, connection, work},
    shell::{FRAME, MAIN_MIN, PANEL_MIN},
};
use lil_rune_core::{
    Api, Failure, Inbox, Link, Prepared, Pulse, SecretStore, follow, link,
    model::{self, Thread},
    protocol::{
        Account, Agent, Empty, Preferences, ProjectView, Sidebar,
        methods::{CLIENT_ISSUE, Method},
    },
};
use rune_kit::shell::PaneState;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{cell::Cell, path::PathBuf, sync::Arc, time::SystemTime};
use tokio::{runtime::Runtime, task::AbortHandle};

/// How many places Back remembers.
const TRAIL: usize = 50;

/// What the main area shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    /// Start a conversation.
    #[default]
    New,
    Thread(String),
    Settings(Section),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    General,
    Projects,
    Accounts,
    Devices,
    Tasks,
    Tools,
    Import,
    Connection,
}

impl Section {
    pub const ALL: [(Self, &'static str); 8] = [
        (Self::General, "General"),
        (Self::Projects, "Projects"),
        (Self::Accounts, "Accounts"),
        (Self::Devices, "Devices"),
        (Self::Tasks, "Tasks"),
        (Self::Tools, "Tools"),
        (Self::Import, "Import"),
        (Self::Connection, "Connection"),
    ];
}

/// The panel beside an open conversation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    Changes,
    Files,
    Terminal,
    Agents,
}

impl Pane {
    pub const ALL: [(Self, &'static str); 4] = [
        (Self::Changes, "Changes"),
        (Self::Files, "Files"),
        (Self::Terminal, "Terminal"),
        (Self::Agents, "Agents"),
    ];
}

/// Why a refresh is happening. A hint carries no state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hint {
    /// Connected, reconnected or an unscoped change. Reload what's visible.
    Everything,
    /// Something in this project changed.
    Project(String),
}

impl Hint {
    pub fn touches(&self, project: Option<&str>) -> bool {
        match self {
            Self::Everything => true,
            Self::Project(id) => project.is_none_or(|project| project == id),
        }
    }
}

/// Lists that several features read. The named feature owns the loading.
#[derive(Default)]
pub struct Shared {
    /// `sidebar`
    pub threads: Vec<Thread>,
    /// `sidebar`
    pub projects: Vec<ProjectView>,
    /// `sidebar`. `None` for a filtered reader.
    pub sidebar: Option<Sidebar>,
    /// `accounts`
    pub accounts: Vec<Account>,
    /// `accounts`
    pub agents: Vec<Agent>,
    /// `accounts`
    pub preferences: Option<Preferences>,
}

/// A question that must be answered before something irreversible.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub action: String,
    pub danger: bool,
    pub run: Box<dyn FnOnce(&mut App)>,
}

pub struct Notice {
    pub id: u64,
    pub text: String,
    /// When to remove it, on the window's clock.
    pub until: Option<f64>,
}

/// A command whose outcome isn't known. It stays until the person resolves it.
pub struct Unresolved {
    pub item: Prepared,
    pub failure: Option<Failure>,
    pub retrying: bool,
}

pub struct App {
    pub link: Link<App>,
    inbox: Inbox<App>,
    /// Kept alive for background work. Tests may bring their own.
    _runtime: Option<Runtime>,
    /// Private app data. Never inside a repository.
    pub data: PathBuf,
    pub secrets: Arc<dyn SecretStore>,

    /// `None` until a server is verified. `connection` shows setup then.
    pub api: Option<Arc<Api>>,
    /// Bumped on every connect and disconnect. Late replies are dropped.
    epoch: u64,
    /// The server last connected to. Typed text kept across a disconnect
    /// belongs to it.
    device: Option<String>,
    pub(crate) stream: Option<AbortHandle>,
    /// Whether the refresh stream is up. When it isn't, views are stale.
    pub live: bool,
    pub stream_failure: Option<Failure>,
    /// The token stopped working and cached state was discarded.
    pub revoked: bool,

    pub route: Route,
    /// Where Back and Forward lead, nearest last.
    behind: Vec<Route>,
    ahead: Vec<Route>,
    pub pane: Pane,
    pub sidebar_pane: PaneState,
    pub inspector: PaneState,
    /// The window's width when it was last drawn.
    pub window: Cell<f32>,
    /// The person chose to quit and lose unsaved edits.
    pub quitting: bool,
    /// A link the person agreed to open.
    pub open_link: Option<String>,
    pub shared: Shared,
    pub unresolved: Vec<Unresolved>,
    /// The newest confirmed choice about each thing, so an older one that's
    /// still unconfirmed can't undo it.
    chosen: Vec<Prepared>,
    pub confirm: Option<Confirm>,
    /// Counts questions. Each is a new dialog, so focus never carries over
    /// from another one's button.
    pub asked: u64,
    /// Where keyboard focus goes next, for work that finishes without a press.
    pub focus: Option<String>,
    /// The same for a reply: the control, and the parts of the page that end
    /// with it. Focus moves only from there, never from someone who moved on.
    pub follow: Option<(&'static str, &'static [&'static str])>,
    /// A place to scroll to, for a result that may land out of view.
    pub reveal: Option<String>,
    /// What a screen reader says next.
    pub say: Vec<String>,
    pub notices: Vec<Notice>,
    next_notice: u64,

    pub features: features::States,
}

/// What a finished command leaves for its caller.
pub type Outcome<T> = Result<T, Failure>;

impl App {
    pub fn new(runtime: Runtime, data: PathBuf, secrets: Arc<dyn SecretStore>) -> Self {
        let handle = runtime.handle().clone();
        Self::build(handle, Some(runtime), data, secrets)
    }

    /// Use a runtime someone else keeps alive.
    pub fn with_handle(
        handle: tokio::runtime::Handle,
        data: PathBuf,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self::build(handle, None, data, secrets)
    }

    fn build(
        handle: tokio::runtime::Handle,
        runtime: Option<Runtime>,
        data: PathBuf,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let (link, inbox) = link(handle);
        Self {
            link,
            inbox,
            _runtime: runtime,
            data,
            secrets,
            api: None,
            epoch: 0,
            device: None,
            stream: None,
            live: false,
            stream_failure: None,
            revoked: false,
            route: Route::New,
            behind: vec![],
            ahead: vec![],
            pane: Pane::default(),
            sidebar_pane: PaneState::new(264.0).range(200.0, 420.0),
            inspector: PaneState::new(440.0).range(PANEL_MIN, 900.0).collapsed(),
            window: Cell::new(0.0),
            quitting: false,
            open_link: None,
            shared: Shared::default(),
            unresolved: vec![],
            chosen: vec![],
            confirm: None,
            asked: 0,
            focus: None,
            follow: None,
            reveal: None,
            say: vec![],
            notices: vec![],
            next_notice: 0,
            features: features::States::default(),
        }
    }

    /// Run finished background work. Returns whether anything changed.
    pub fn poll(&mut self) -> bool {
        let jobs = self.inbox.drain();
        let changed = !jobs.is_empty();
        for job in jobs {
            job(self);
        }
        self.say.extend(self.features.transcript.take_answer());
        changed
    }

    // Connection

    /// Show a verified server and start following it.
    pub fn connected(&mut self, api: Arc<Api>) {
        self.disconnect();
        let device = Some(api.device_id().to_owned());
        if self.device != device {
            self.features.leave();
            self.device = device;
        }
        self.revoked = false;
        self.unresolved = api
            .outbox
            .unresolved()
            .into_iter()
            .map(|item| Unresolved {
                item,
                failure: None,
                retrying: false,
            })
            .collect();
        self.api = Some(api.clone());
        // Subscribe before loading, so nothing changes unseen in between.
        // The first `Ready` loads everything.
        let (link, epoch) = (self.link.clone(), self.epoch);
        let work = follow(api, move |pulse| {
            link.post(move |app| {
                if app.epoch == epoch {
                    app.pulse(pulse);
                }
            });
            true
        });
        self.stream = Some(self.link.run(work, |_, ()| {}));
    }

    /// Forget the server and everything loaded from it.
    pub fn disconnect(&mut self) {
        if let Some(stream) = self.stream.take() {
            stream.abort();
        }
        self.epoch += 1;
        self.api = None;
        self.live = false;
        self.stream_failure = None;
        self.route = Route::New;
        self.behind.clear();
        self.ahead.clear();
        self.shared = Shared::default();
        self.unresolved.clear();
        self.chosen.clear();
        self.confirm = None;
        self.features.forget();
    }

    fn pulse(&mut self, pulse: Pulse) {
        match pulse {
            Pulse::Ready => {
                self.live = true;
                self.stream_failure = None;
                self.refresh(&Hint::Everything);
            }
            Pulse::Changed(hint) => {
                let hint = hint.project_id.map_or(Hint::Everything, Hint::Project);
                self.refresh(&hint);
            }
            Pulse::Moved => connection::reconnect(self),
            Pulse::Lost(failure) => {
                self.live = false;
                if failure.revoked() {
                    self.revoke();
                } else {
                    self.stream_failure = Some(failure);
                }
            }
        }
    }

    fn revoke(&mut self) {
        self.disconnect();
        self.revoked = true;
    }

    /// Ask every feature to reload what it shows.
    pub fn refresh(&mut self, hint: &Hint) {
        for feature in FEATURES {
            (feature.refresh)(self, hint);
        }
    }

    /// Ask for a project's access again. Call it only from a press that says
    /// so, after its tools reported that access ended.
    pub fn renew_project(&mut self, project: &str) {
        if let Some(api) = &self.api {
            api.renew_project(project);
        }
    }

    // Navigation

    pub fn go(&mut self, route: Route) {
        if self.route == route {
            return;
        }
        self.ahead.clear();
        let from = std::mem::replace(&mut self.route, route);
        self.behind.push(from);
        if self.behind.len() > TRAIL {
            self.behind.remove(0);
        }
        self.arrived();
    }

    /// Return to where the person was. False when there's nowhere to go.
    pub fn back(&mut self) -> bool {
        let Some(route) = self.behind.pop() else {
            return false;
        };
        let from = std::mem::replace(&mut self.route, route);
        self.ahead.push(from);
        self.arrived();
        true
    }

    /// Undo `back`.
    pub fn forward(&mut self) -> bool {
        let Some(route) = self.ahead.pop() else {
            return false;
        };
        let from = std::mem::replace(&mut self.route, route);
        self.behind.push(from);
        self.arrived();
        true
    }

    fn arrived(&mut self) {
        for feature in FEATURES {
            (feature.opened)(self);
        }
    }

    pub fn open_thread(&mut self, id: impl Into<String>) {
        self.go(Route::Thread(id.into()));
    }

    pub fn show_pane(&mut self, pane: Pane) {
        self.pane = pane;
        self.inspector.set_open(true);
        for feature in FEATURES {
            (feature.opened)(self);
        }
    }

    /// Whether the window is too small to show both sides of a conversation.
    /// The panel stays and the sidebar steps aside, so opening either works.
    pub fn crowded(&self) -> bool {
        let needed = self.sidebar_pane.width() + PANEL_MIN + MAIN_MIN;
        self.paneled()
            && self.inspector.is_open()
            && self.sidebar_pane.is_open()
            && self.window.get() < needed
    }

    /// The panel's width as drawn, which leaves room for the conversation.
    pub fn panel_width(&self) -> f32 {
        let side = if self.sidebar_pane.is_open() && !self.crowded() {
            self.sidebar_pane.width()
        } else {
            FRAME
        };
        let room = (self.window.get() - side - MAIN_MIN).max(PANEL_MIN);
        self.inspector.width().min(room)
    }

    /// The project on screen: the open conversation's, or the one chosen for a
    /// new conversation on this device.
    pub fn on_project(&self) -> Option<&str> {
        match self.route {
            Route::New => composer::project(self),
            Route::Thread(_) => self.thread()?.project_id.as_deref(),
            Route::Settings(_) => None,
        }
    }

    /// Whether there's anything for the side panel to show.
    pub fn paneled(&self) -> bool {
        self.thread().is_some() || (self.route == Route::New && self.on_project().is_some())
    }

    /// Whether this panel is on screen.
    pub fn pane_visible(&self, pane: Pane) -> bool {
        self.pane == pane && self.inspector.is_open() && self.paneled()
    }

    pub fn thread_id(&self) -> Option<&str> {
        match &self.route {
            Route::Thread(id) => Some(id),
            _ => None,
        }
    }

    /// The open conversation as the shared list last saw it.
    pub fn thread(&self) -> Option<&Thread> {
        let id = self.thread_id()?;
        self.shared.threads.iter().find(|t| t.thread_id == id)
    }

    pub fn project(&self, id: &str) -> Option<&ProjectView> {
        self.shared.projects.iter().find(|p| p.project_id == id)
    }

    /// Whether this device runs the conversation.
    pub fn owns(&self, thread: &Thread) -> bool {
        self.api
            .as_ref()
            .is_some_and(|api| api.device_id() == thread.owner_id)
    }

    // The server

    /// Whether to enable an action. Always ask before drawing a control.
    pub fn allows<I, O>(&self, method: Method<I, O>, project: Option<&str>) -> bool {
        self.api
            .as_ref()
            .is_some_and(|api| api.allows(method, project))
    }

    /// Read into a protocol type.
    pub fn read<I, O>(
        &mut self,
        method: Method<I, O>,
        input: I,
        project: Option<&str>,
        done: impl FnOnce(&mut App, Outcome<O>) + Send + 'static,
    ) where
        I: Serialize + Send + Sync + 'static,
        O: DeserializeOwned + Send + 'static,
    {
        self.load(method, input, project, done);
    }

    /// Read into a tolerant type, usually one from `lil_rune_core::model`.
    pub fn load<I, O, M>(
        &mut self,
        method: Method<I, O>,
        input: I,
        project: Option<&str>,
        done: impl FnOnce(&mut App, Outcome<M>) + Send + 'static,
    ) where
        I: Serialize + Send + Sync + 'static,
        O: Send + 'static,
        M: DeserializeOwned + Send + 'static,
    {
        self.load_abortable(method, input, project, done);
    }

    /// [`App::load`] for a long wait that its view may abandon. Aborting
    /// drops the request. `None` means nothing was sent.
    pub fn load_abortable<I, O, M>(
        &mut self,
        method: Method<I, O>,
        input: I,
        project: Option<&str>,
        done: impl FnOnce(&mut App, Outcome<M>) + Send + 'static,
    ) -> Option<AbortHandle>
    where
        I: Serialize + Send + Sync + 'static,
        O: Send + 'static,
        M: DeserializeOwned + Send + 'static,
    {
        let Some(api) = self.api.clone() else {
            done(self, Err(Failure::Offline));
            return None;
        };
        let (epoch, project) = (self.epoch, project.map(str::to_owned));
        let work = async move {
            let value = api.read_json(method, &input, project.as_deref()).await?;
            model::read::<M>(&value)
        };
        Some(self.link.run(work, move |app, result: Outcome<M>| {
            if app.epoch != epoch {
                return;
            }
            // A revoked project token closes that project's tools, not the app.
            done(app, result);
        }))
    }

    /// Send a new command once. `label` says what it does in the person's
    /// words, for the recovery list. `done` always runs, so an uncertain
    /// outcome can keep the draft. The app itself tracks the retry.
    pub fn send<I, O>(
        &mut self,
        method: Method<I, O>,
        input: I,
        project: Option<&str>,
        label: impl Into<String>,
        done: impl FnOnce(&mut App, Outcome<O>) + Send + 'static,
    ) where
        I: Serialize + Send + Sync + 'static,
        O: DeserializeOwned + Send + 'static,
    {
        let Some(api) = self.api.clone() else {
            return done(self, Err(Failure::Offline));
        };
        let item = match api.prepare(method, &input, project, label) {
            Ok(item) => item,
            Err(failure) => return done(self, Err(failure)),
        };
        let epoch = self.epoch;
        let sent = item.clone();
        let work = async move { api.command::<O>(&sent).await };
        self.link.run(work, move |app, result: Outcome<O>| {
            if app.epoch != epoch {
                return;
            }
            if result.is_ok() {
                app.choose(&item);
            }
            if let Err(failure) = &result
                && failure.uncertain()
            {
                app.unresolved.push(Unresolved {
                    item,
                    failure: Some(failure.clone()),
                    retrying: false,
                });
                app.unresolved.sort_by_key(|entry| entry.item.made);
            }
            done(app, result);
        });
    }

    /// A confirmed choice settles the older ones about the same thing.
    fn choose(&mut self, item: &Prepared) {
        let older: Vec<String> = self
            .unresolved
            .iter()
            .filter(|entry| !entry.retrying && overtakes(item, &entry.item))
            .map(|entry| entry.item.request_id.clone())
            .collect();
        for id in &older {
            self.dismiss(id);
        }
        if subject(&item.method).is_some() {
            self.chosen.retain(|old| !overtakes(item, old));
            self.chosen.push(item.clone());
        }
    }

    /// Whether a newer choice about the same thing was made, confirmed or not.
    /// Repeating this one could undo it.
    pub fn overtaken(&self, item: &Prepared) -> bool {
        let waiting = self.unresolved.iter().map(|entry| &entry.item);
        waiting.chain(&self.chosen).any(|new| overtakes(new, item))
    }

    /// Resend the exact saved request. Only a person's press may call this.
    pub fn retry(&mut self, request_id: &str) {
        let mut entries = self.unresolved.iter();
        let entry = entries.find(|entry| entry.item.request_id == request_id);
        if entry.is_none_or(|entry| self.overtaken(&entry.item)) {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(entry) = self.unresolved_mut(request_id) else {
            return;
        };
        if entry.item.method == CLIENT_ISSUE.name() {
            // Its answer holds a token, which only that page can show.
            return connection::recover_token(self, request_id);
        }
        if std::mem::replace(&mut entry.retrying, true) {
            return;
        }
        let (item, epoch) = (entry.item.clone(), self.epoch);
        let (id, sent) = (request_id.to_owned(), item.clone());
        let work = async move { api.send(&item).await };
        self.link.run(work, move |app, result: Outcome<Value>| {
            if app.epoch != epoch {
                return;
            }
            let label = sent.label.clone();
            match result {
                Ok(value) => {
                    app.unresolved.retain(|entry| entry.item.request_id != id);
                    app.choose(&sent);
                    composer::settled(app, &id, &value);
                    work::settled(app, &sent);
                    accounts::resumed(app, &sent, &value);
                    app.after_notice();
                    app.notify(format!("Confirmed: {label}"));
                }
                Err(failure) if failure.answers_command() => {
                    app.unresolved.retain(|entry| entry.item.request_id != id);
                    app.notify(format!("{label}: {failure}"));
                }
                Err(failure) => {
                    if let Some(entry) = app.unresolved_mut(&id) {
                        entry.retrying = false;
                        entry.failure = Some(failure);
                    }
                }
            }
            app.refresh(&Hint::Everything);
        });
    }

    /// Stop tracking a command after checking what happened.
    pub fn dismiss(&mut self, request_id: &str) {
        if let Some(api) = &self.api {
            api.outbox.resolve(request_id);
        }
        self.unresolved
            .retain(|entry| entry.item.request_id != request_id);
    }

    /// The pressed notice is gone, so keyboard focus needs a place to go.
    pub fn after_notice(&mut self) {
        self.focus = match self.route {
            Route::Settings(_) => None,
            _ => Some("composer-text".into()),
        };
    }

    fn unresolved_mut(&mut self, request_id: &str) -> Option<&mut Unresolved> {
        self.unresolved
            .iter_mut()
            .find(|entry| entry.item.request_id == request_id)
    }

    // Feedback

    pub fn notify(&mut self, text: impl Into<String>) {
        self.next_notice += 1;
        self.notices.push(Notice {
            id: self.next_notice,
            text: text.into(),
            until: None,
        });
        if self.notices.len() > 4 {
            self.notices.remove(0);
        }
    }

    pub fn ask(&mut self, confirm: Confirm) {
        self.asked += 1;
        self.confirm = Some(confirm);
    }
}

/// Whether a newer choice replaces an older one, so that repeating the older
/// one would undo it. For example, turning tasks off after turning them on.
fn overtakes(new: &Prepared, old: &Prepared) -> bool {
    if new.made <= old.made {
        return false;
    }
    let Some((kind, names)) = subject(&new.method) else {
        return false;
    };
    let (Ok(now), Ok(before)) = (new.value(), old.value()) else {
        return false;
    };
    // Pinning and moving both decide where a conversation is listed.
    let changes = |name: &str| match name {
        "pinned" | "placement" => !now["pinned"].is_null() || !now["placement"].is_null(),
        _ => !now[name].is_null(),
    };
    subject(&old.method).is_some_and(|(other, _)| other == kind)
        && names.iter().all(|name| now[name] == before[name])
        // An update can change one thing and leave another alone.
        && (kind != "conversation"
            || before
                .as_object()
                .is_some_and(|fields| fields.iter().all(|(name, value)| value.is_null() || changes(name))))
}

/// What a command decides, and the inputs that name it. Repeating one of these
/// late could undo a newer choice.
fn subject(method: &str) -> Option<(&'static str, &'static [&'static str])> {
    Some(match method {
        "extension.enable" | "extension.revoke" => ("extension", &["projectId", "path"]),
        "preferences.set" => ("preference", &["key"]),
        "project.bind" => ("folder", &["projectId"]),
        "project.update" => ("project", &["projectId"]),
        "section.rename" => ("section", &["sectionId"]),
        "sidebar.group" => ("grouping", &[]),
        "task.configure" => ("tasks", &[]),
        "task.pause" => ("task", &["taskId"]),
        "thread.update" => ("conversation", &["threadId"]),
        _ => return None,
    })
}

/// Input for the many methods that take none.
pub const EMPTY: Empty = Empty {};

/// Milliseconds since 1970, as the server reports times.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}
