//! Shared state and the only paths to the server. Features keep their own
//! state in `features/<name>` and reach the server through [`App::read`],
//! [`App::load`] and [`App::send`].

use crate::{
    features::{
        self, FEATURES, accounts, area, changes, composer, connection, devices, transcript, work,
    },
    shell::{FRAME, MAIN_MIN, PANEL_MIN},
};
use lil_rune_core::{
    Api, Failure, Inbox, Link, Place, Prepared, Pulse, SecretStore, follow, link,
    model::{self, Thread},
    protocol::{
        Account, Agent, Empty, Preferences, ProjectView, Sidebar,
        methods::{
            CLIENT_ISSUE, DEVICE_INVITE, Method, PROJECT_LIST, QUEUE_ADD, REMOTE_LOGIN_START,
            REMOTE_THREAD_START, REMOTE_TURN_START, SUBAGENT_START, TASK_CREATE, THREAD_FORK,
            THREAD_REWIND, THREAD_START, TURN_RETRY, TURN_START, TURN_STEER,
        },
    },
};
use rune_kit::shell::PaneState;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Instant, SystemTime},
};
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
    /// It stays while the pointer or focus is on it.
    pub pointed: bool,
    pub focused: bool,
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
    pub epoch: u64,
    /// The server last connected to. Typed text kept across a disconnect
    /// belongs to it.
    pub device: Option<String>,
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
    /// How high it is.
    pub height: Cell<f32>,
    /// The person chose to quit and lose unsaved edits.
    pub quitting: bool,
    /// A link the person agreed to open.
    pub open_link: Option<String>,
    pub shared: Shared,
    pub unresolved: Vec<Unresolved>,
    /// The newest confirmed choice about each thing, so an older one that's
    /// still unconfirmed can't undo it.
    chosen: Vec<Prepared>,
    /// Commands on their way for the first time.
    sending: Vec<Prepared>,
    /// Requests whose answer was shown. Another copy of it changes nothing.
    shown: HashSet<String>,
    pub confirm: Option<Confirm>,
    /// Counts questions. Each is a new dialog, so focus never carries over
    /// from another one's button.
    pub asked: u64,
    /// Where keyboard focus goes next, for work that finishes without a press.
    pub focus: Option<String>,
    /// A branch of the open conversation that's ready to be opened.
    pub branch: Option<transcript::Branch>,
    /// The same for a reply: the control, and the parts of the page that end
    /// with it. Focus moves only from there, never from someone who moved on.
    pub follow: Option<(String, &'static [&'static str])>,
    /// The same, for something that happened by itself. It moves only keyboard
    /// focus that is on one of these controls, about to go away.
    pub leave: Vec<(String, Vec<String>)>,
    /// A pressed control, and where focus goes once it's gone.
    pub heir: Option<(String, String)>,
    /// What had keyboard focus when the same server came back. Its page goes
    /// away until it's read again.
    pub back: Option<Back>,
    /// The side panel was open, and stays while its subject is read again.
    pub held: bool,
    /// The part of the window that had keyboard focus last. When the control
    /// that had it goes away, Tab goes on from there.
    pub part: Option<String>,
    /// A Tab that went on in that part, with Shift or not, and when. The part
    /// may have nothing to go to.
    pub tabbed: Option<(bool, Instant)>,
    /// What takes room above the message box: prompts that wait, and whether
    /// the agent asks something.
    pub above: (usize, bool),
    /// A place to scroll to, for a result that may land out of view.
    pub reveal: Option<String>,
    /// A part whose size just changed. If a control there has focus, it's
    /// kept in view.
    pub keep: Option<&'static str>,
    /// What last had focus outside the notices, to give it back after one:
    /// where it is on the page, and its key.
    pub before: Option<(String, String)>,
    /// The notice that a press on it ended, by its part of the page. Give
    /// focus back.
    pub give_back: Vec<String>,
    /// The unconfirmed actions whose retry was pressed.
    pressed: Vec<String>,
    /// The page just changed, so what has focus may be on its way out.
    pub turned: bool,
    /// The notice that focus was last seen in.
    pub noticed: Option<String>,
    /// The words of the one unconfirmed action don't fit, so they scroll.
    pub clipped: bool,
    /// Other parts whose words don't fit, so they scroll, by key.
    pub overflow: HashSet<&'static str>,
    /// The one of them that has focus. It keeps that even if it comes to fit.
    pub scrolling: Option<&'static str>,
    /// Whether the keyboard is on those words.
    pub reading: bool,
    /// What a screen reader says next.
    pub say: Vec<String>,
    pub notices: Vec<Notice>,
    next_notice: u64,

    pub features: features::States,
}

/// See [`App::back`].
#[derive(Default)]
pub struct Back {
    /// The control and its place in the window, once known.
    pub to: Option<(String, String)>,
    /// When this began.
    pub since: Option<Instant>,
    /// It went away.
    pub gone: bool,
    /// Something was just clicked, which may have let go of it.
    pub clicked: bool,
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
            height: Cell::new(0.0),
            quitting: false,
            open_link: None,
            shared: Shared::default(),
            unresolved: vec![],
            chosen: vec![],
            sending: vec![],
            shown: HashSet::new(),
            confirm: None,
            asked: 0,
            focus: None,
            branch: None,
            follow: None,
            leave: vec![],
            heir: None,
            back: None,
            held: false,
            part: None,
            tabbed: None,
            above: (0, false),
            reveal: None,
            keep: None,
            before: None,
            give_back: vec![],
            pressed: vec![],
            turned: false,
            noticed: None,
            clipped: false,
            overflow: HashSet::new(),
            scrolling: None,
            reading: false,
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
        if let Some(words) = self.features.transcript.take_answer() {
            self.say.push(words);
            // What the turn's end takes away.
            let gone = ["transcript-status", "composer-other", "composer-stop"];
            let gone = gone.map(str::to_owned).to_vec();
            self.leave.push(("composer-text".into(), gone));
        }
        changed
    }

    // Connection

    /// Show a verified server and start following it.
    pub fn connected(&mut self, api: Arc<Api>) {
        let device = Some(api.device_id().to_owned());
        let same = self.device == device;
        // The rest are on disk.
        let (kept, lost): (Vec<_>, _) = std::mem::take(&mut self.unresolved)
            .into_iter()
            .filter(|entry| entry.item.unsaved())
            .partition(|entry| same && api.repeatable(&entry.item));
        self.unresolved = lost;
        let chosen = std::mem::take(&mut self.chosen);
        if !same {
            self.sending.clear();
        }
        self.disconnect();
        if same {
            // Those kept above still mustn't undo a newer choice.
            self.chosen = chosen;
        }
        if !same {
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
            .chain(kept.into_iter().map(|entry| Unresolved {
                retrying: false,
                ..entry
            }))
            .collect();
        self.unresolved.sort_by_key(|entry| entry.item.made);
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
        for entry in std::mem::take(&mut self.unresolved) {
            if entry.item.unsaved() {
                self.unconfirmed(&entry.item);
            }
        }
        self.chosen.clear();
        self.confirm = None;
        crate::features::ending(self);
        self.features.forget();
    }

    fn pulse(&mut self, pulse: Pulse) {
        match pulse {
            Pulse::Ready => {
                self.live = true;
                if self.stream_failure.take().is_some() {
                    self.say.push("Connected again.".into());
                }
                self.refresh(&Hint::Everything);
            }
            Pulse::Changed(hint) => {
                let hint = hint.project_id.map_or(Hint::Everything, Hint::Project);
                self.refresh(&hint);
            }
            Pulse::Moved => connection::moved(self),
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

    /// Access ended. Nothing that lets someone in stays.
    pub fn revoke(&mut self) {
        self.disconnect();
        self.features.hide();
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
        self.heir = None;
        self.before = None;
        self.turned = true;
        // The page that Tab would go on in is gone.
        if self.part.as_deref().is_some_and(|part| part != "side") {
            self.part = Some(match self.route {
                Route::Settings(section) => format!("settings-{section:?}"),
                _ => "main".into(),
            });
        }
        for feature in FEATURES {
            (feature.opened)(self);
        }
    }

    pub fn open_thread(&mut self, id: impl Into<String>) {
        self.go(Route::Thread(id.into()));
    }

    /// Open a page of the settings from a link elsewhere.
    pub fn open_settings(&mut self, section: Section) {
        self.go(Route::Settings(section));
        self.focus = Some(format!("settings-tab-{section:?}"));
    }

    /// The pressed control goes away because of its press.
    /// It may take a reply, so this holds until focus goes elsewhere.
    pub fn pass(&mut self, from: impl Into<String>, to: impl Into<String>) {
        self.heir = Some((from.into(), to.into()));
    }

    /// Open a conversation from a control that goes away with its page.
    pub fn visit(&mut self, id: impl Into<String>) {
        self.open_thread(id);
        let title = self
            .thread()
            .map(|thread| crate::ui::visible(&thread.title));
        self.say
            .push(title.unwrap_or_else(|| "Conversation".into()));
        self.focus = Some("composer-text".into());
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
        let held = self.held && self.features.sidebar.reading();
        match self.route {
            Route::Thread(_) => held || self.thread().is_some(),
            Route::New => held || self.on_project().is_some(),
            Route::Settings(_) => false,
        }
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
        let mut item = match api.prepare(method, &input, project, label) {
            Ok(item) => item,
            Err(failure) => return done(self, Err(failure)),
        };
        item.place = self.place(&item);
        self.sending.push(item.clone());
        let epoch = self.epoch;
        let (sent, then) = (item.clone(), api.clone());
        let work = async move { api.answer::<O>(&sent).await };
        self.link
            .run(work, move |app, result: Outcome<(O, Value)>| {
                app.sending
                    .retain(|sent| sent.request_id != item.request_id);
                if app.epoch != epoch {
                    let result = result.map(|(_, value)| value);
                    return app.late(&then, &item, true, result);
                }
                let result = result.map(|(output, _)| output);
                if result.is_ok() {
                    app.choose(&item);
                    // It's only seen once it was copied or shown.
                    if item.method == CLIENT_ISSUE.name() {
                        app.hold(&item);
                    }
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

    /// An answer that came after its connection ended.
    fn late(&mut self, then: &Api, item: &Prepared, first: bool, result: Outcome<Value>) {
        let id = &item.request_id;
        if self.shown.contains(id) {
            return;
        }
        // An earlier try may have worked, whatever this one says.
        let only = first && self.unresolved_mut(id).is_none_or(|e| e.failure.is_none());
        let known = match &result {
            Ok(_) => true,
            Err(failure) if only => !failure.uncertain(),
            Err(failure) => failure.answers_command(),
        };
        let here = |api: &Arc<Api>| api.device_id() == then.device_id() && api.repeatable(item);
        // Until the drafts are read, nothing can be cleared from them.
        let typed = shows(item) && item.method != CLIENT_ISSUE.name();
        let ready = composer::ready(self) || !typed;
        let back = ready && self.api.as_ref().is_some_and(here);
        // The same device through another token shares its drafts.
        let device = self.api.as_ref().map(|api| api.device_id());
        let shared = ready && device == Some(then.device_id());
        // Terminals show what became of theirs.
        let quiet = item.method.starts_with("terminal.");
        match result {
            Ok(value) => {
                remember(then, item);
                if back && !quiet {
                    self.confirmed(item, &value);
                    return self.refresh(&Hint::Everything);
                }
                if shared && !quiet {
                    self.notify(format!("Confirmed: {}", item.label));
                    if composer::settled(self, item, &value) {
                        return;
                    }
                }
                if shows(item) {
                    let mut item = item.clone();
                    item.confirmed = true;
                    then.outbox.keep(&item);
                    if let Some(entry) = self.unresolved_mut(id) {
                        entry.item = item;
                        entry.failure = None;
                    }
                    return;
                }
                if !quiet && !shared {
                    self.notify(format!("Confirmed: {}", item.label));
                }
            }
            Err(failure) if known && !quiet => {
                composer::declined(self, id);
                self.notify(format!("{}: {failure}", item.label));
            }
            Err(_) if first && item.unsaved() && !quiet => {
                self.unconfirmed(item);
                // It may have worked, so nothing older may undo it.
                if back {
                    self.chosen.push(item.clone());
                }
            }
            Err(_) => {}
        }
        if known {
            self.settle(item);
            // One that's on its way again waits for that answer.
            if self.unresolved_mut(id).is_some_and(|entry| !entry.retrying) {
                self.unlist(id);
            }
        }
    }

    /// What became of this is known, so pages stop calling it unconfirmed. They
    /// don't say which action they mean, so another one like it that's still
    /// open keeps their word.
    fn settle(&mut self, item: &Prepared) {
        let mut rest = self.unresolved.iter().map(|entry| &entry.item);
        let open = rest.any(|other| {
            other.request_id != item.request_id && area(&other.method) == area(&item.method)
        });
        if !open {
            self.features.settled(&item.method);
        }
    }

    /// The server did what a saved command asked. Go on as if its first answer
    /// had come.
    fn confirmed(&mut self, item: &Prepared, value: &Value) {
        let id = &item.request_id;
        if item.method != CLIENT_ISSUE.name() {
            self.shown.insert(id.clone());
        }
        self.unlist(id);
        self.settle(item);
        self.choose(item);
        composer::settled(self, item, value);
        work::settled(self, item);
        accounts::resumed(self, item, value);
        connection::resumed(self, item, value);
        devices::resumed(self, item, value);
        transcript::resumed(self, item, value);
        changes::resumed(self, item, value);
        // A token says so by being shown, and this would cover its buttons.
        if item.method != CLIENT_ISSUE.name() {
            self.notify(format!("Confirmed: {}", item.label));
        }
    }

    /// The server did this, but nobody saw what came of it. List it until a
    /// person asks to see it.
    pub fn hold(&mut self, item: &Prepared) {
        let mut item = item.clone();
        item.confirmed = true;
        if let Some(api) = &self.api {
            api.outbox.keep(&item);
        }
        self.unresolved
            .retain(|entry| entry.item.request_id != item.request_id);
        self.unresolved.push(Unresolved {
            item,
            failure: None,
            retrying: false,
        });
        self.unresolved.sort_by_key(|entry| entry.item.made);
    }

    /// What came of a held request is on screen now.
    pub fn seen(&mut self, request_id: &str) {
        self.shown.insert(request_id.to_owned());
        self.dismiss(request_id);
    }

    /// A confirmed choice settles the older ones about the same thing, and
    /// ends the offer to retry any that would undo part of it.
    fn choose(&mut self, item: &Prepared) {
        if choice(item).is_none() {
            return;
        }
        for entry in &mut self.unresolved {
            entry.item.outdated |= undoes(item, &entry.item);
        }
        let older = self.unresolved.iter().map(|entry| &entry.item);
        let older: Vec<_> = older
            .filter(|old| settles(item, old))
            .map(|old| old.request_id.clone())
            .collect();
        // One that's on its way again says so until it's back.
        self.unresolved
            .retain(|entry| entry.retrying || !older.contains(&entry.item.request_id));
        // It mustn't be offered after reconnecting either, when nothing
        // remembers this choice. One still on its way isn't listed, but saved.
        if let Some(api) = &self.api {
            remember(api, item);
        }
        self.chosen.retain(|old| !settles(item, old));
        self.chosen.push(item.clone());
    }

    /// Whether a newer choice about the same thing was made, confirmed or not.
    /// Repeating this one could undo it.
    pub fn overtaken(&self, item: &Prepared) -> bool {
        let waiting = self.unresolved.iter().map(|entry| &entry.item);
        let made = waiting.chain(&self.chosen).chain(&self.sending);
        item.outdated || made.into_iter().any(|new| undoes(new, item))
    }

    /// Where this command acts now.
    fn place(&self, item: &Prepared) -> Place {
        let Ok(input) = item.value() else {
            return Place::Unknown;
        };
        let project = match item.method.as_str() {
            // These are about the project itself, or go to another device.
            method if method.starts_with("project.") || method.starts_with("remote.") => None,
            method if method == CLIENT_ISSUE.name() && !tied(&input) => None,
            // A conversation's first turn with access settles where it works.
            method if method == TURN_START.name() => {
                let id = input["threadId"].as_str();
                match id.filter(|_| input["access"] != "none") {
                    None => None,
                    Some(id) => match composer::project_of(self, id) {
                        Some(project) => project,
                        None => return Place::Unknown,
                    },
                }
            }
            _ => input["projectId"].as_str().map(str::to_owned),
        };
        match project {
            None => Place::Any,
            Some(id) => match self.project(&id) {
                Some(project) => Place::At(id, project.path.clone()),
                None => Place::Unknown,
            },
        }
    }

    /// Whether repeating this would, or could, act in a different folder than
    /// the one it was made for. A press on Retry asks the server again.
    pub fn moved(&self, item: &Prepared) -> bool {
        match &item.place {
            _ if item.confirmed => false,
            Place::Any => false,
            Place::Unknown => true,
            Place::At(id, path) => {
                let now = self.project(id).map(|project| &project.path);
                now.is_some_and(|now| now != path)
            }
        }
    }

    /// Resend the exact saved request. Only a person's press may call this.
    pub fn retry(&mut self, request_id: &str) {
        let mut entries = self.unresolved.iter();
        let entry = entries.find(|entry| entry.item.request_id == request_id);
        if entry.is_none_or(|entry| {
            let item = &entry.item;
            self.overtaken(item) || self.moved(item)
        }) {
            return;
        }
        let token = entry.is_some_and(|entry| entry.item.method == CLIENT_ISSUE.name());
        if token && !matches!(self.route, Route::Settings(Section::Connection)) {
            // A new token is only ever shown there.
            self.go(Route::Settings(Section::Connection));
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(entry) = self.unresolved_mut(request_id) else {
            return;
        };
        if std::mem::replace(&mut entry.retrying, true) {
            return;
        }
        let (item, epoch) = (entry.item.clone(), self.epoch);
        self.pressed.push(request_id.to_owned());
        let Place::At(project, _) = item.place.clone() else {
            return self.resend(api, item);
        };
        if item.confirmed {
            return self.resend(api, item);
        }
        // The folder may have changed a moment ago.
        let id = request_id.to_owned();
        let look = api.clone();
        let work = async move { look.read_json(PROJECT_LIST, &Empty {}, None).await };
        self.link.run(work, move |app, list: Outcome<Value>| {
            if app.epoch != epoch {
                return;
            }
            let folder = list.map(|list| {
                let mut all = list["projects"].as_array().into_iter().flatten();
                let found = all.find(|found| found["projectId"] == *project);
                found.map(|found| found["path"].as_str().map(str::to_owned))
            });
            let Some(entry) = app.unresolved_mut(&id) else {
                return;
            };
            entry.retrying = false;
            match folder {
                Ok(Some(now)) => {
                    let mut all = app.shared.projects.iter_mut();
                    if let Some(project) = all.find(|known| known.project_id == project) {
                        project.path.clone_from(&now);
                    }
                    let entry = app.unresolved.iter().find(|e| e.item.request_id == id);
                    let same = |place: &Place| matches!(place, Place::At(_, then) if *then == now);
                    if entry.is_some_and(|e| same(&e.item.place) && !app.overtaken(&e.item)) {
                        if let Some(entry) = app.unresolved_mut(&id) {
                            entry.retrying = true;
                        }
                        app.resend(api, item);
                    }
                }
                Ok(None) => {
                    entry.item.place = Place::Unknown;
                }
                Err(failure) => entry.failure = Some(failure),
            }
        });
    }

    fn resend(&mut self, api: Arc<Api>, item: Prepared) {
        let epoch = self.epoch;
        let (id, sent, then) = (item.request_id.clone(), item.clone(), api.clone());
        let work = async move { api.send(&item).await };
        self.link.run(work, move |app, result: Outcome<Value>| {
            if app.epoch != epoch {
                return app.late(&then, &sent, false, result);
            }
            // Its first answer came after all, and was shown.
            if app.unresolved_mut(&id).is_none() {
                return;
            }
            let label = sent.label.clone();
            match result {
                Ok(value) => {
                    app.confirmed(&sent, &value);
                }
                Err(failure) if failure.answers_command() => {
                    app.unlist(&id);
                    app.settle(&sent);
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

    /// The person or the app looked at how things are now, so older choices
    /// about the same thing are settled too.
    pub fn checked(&mut self, request_id: &str) {
        let mut entries = self.unresolved.iter();
        let entry = entries.find(|entry| entry.item.request_id == request_id);
        if let Some(item) = entry.map(|entry| entry.item.clone()) {
            self.dismiss(request_id);
            self.choose(&item);
            self.settle(&item);
            devices::checked(self, &item);
        }
    }

    /// The server refused something, and the page that would say so is gone.
    pub fn missed(&mut self, what: &str, failure: &Failure) {
        if !failure.uncertain() {
            self.notify(format!("{what}: {failure}"));
        }
    }

    /// Say that a command's outcome will never be known here.
    fn unconfirmed(&mut self, item: &Prepared) {
        self.notify(format!(
            "Not confirmed: {}. Check what happened.",
            item.label
        ));
    }

    /// Stop tracking a command after checking what happened.
    pub fn dismiss(&mut self, request_id: &str) {
        if let Some(api) = &self.api {
            api.outbox.resolve(request_id);
        }
        self.unlist(request_id);
    }

    /// Whatever settled it, someone who pressed its retry waited for that.
    fn unlist(&mut self, request_id: &str) {
        self.unresolved
            .retain(|entry| entry.item.request_id != request_id);
        if self.pressed.iter().any(|id| id == request_id) {
            self.pressed.retain(|id| id != request_id);
            self.after_notice(format!("unresolved-{request_id}"));
        }
    }

    /// The pressed notice is gone, so focus goes back to where it was before.
    /// It stays with anyone who went elsewhere while they waited. When there's
    /// nowhere to go back to it's let go: in the message box, what's typed next
    /// would be sent to an agent.
    pub fn after_notice(&mut self, notice: impl Into<String>) {
        self.give_back.push(notice.into());
    }

    /// What new access to a project costs, since a renewed token can't repeat
    /// what the old one sent.
    pub fn renewal_cost(&self, project: &str) -> &'static str {
        let of = lil_rune_core::Authority::Project(project.to_owned());
        if (self.unresolved.iter()).any(|entry| entry.item.authority == of) {
            " Unconfirmed actions in this project can’t be retried after that."
        } else {
            ""
        }
    }

    /// Whether the banner above the page says this already. Saying it again in
    /// every panel would leave a small window no room for anything else.
    pub fn bannered(&self, failure: &Failure) -> bool {
        let stream = self.stream_failure.as_ref();
        let banner = !self.live && stream.is_some_and(|failure| !failure.is("forbidden"));
        banner && matches!(failure, Failure::Offline)
    }

    /// The open section's name in the settings.
    pub fn section_key(&self) -> Option<String> {
        match self.route {
            Route::Settings(section) => Some(format!("settings-tab-{section:?}")),
            _ => None,
        }
    }

    /// Whether a command like this is on its way, or may have been done.
    pub fn awaits(&self, method: &str) -> bool {
        let unclear = self.unresolved.iter().map(|entry| &entry.item);
        let mut open = unclear.chain(&self.sending);
        open.any(|item| item.method == method)
    }

    /// Whether the server did something since that undid this.
    pub fn ended(&self, item: &Prepared, by: &str) -> bool {
        let mut chosen = self.chosen.iter().filter(|new| new.method == by);
        chosen.any(|new| undoes(new, item)) && !self.awaits(by)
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
            pointed: false,
            focused: false,
        });
        if self.notices.len() > 4 {
            // The oldest that nobody is reading or about to close.
            let old = self.notices.iter();
            let idle = old
                .take(4)
                .position(|notice| !notice.pointed && !notice.focused);
            self.notices.remove(idle.unwrap_or(0));
        }
    }

    pub fn ask(&mut self, confirm: Confirm) {
        self.asked += 1;
        // The last question's words may have been longer.
        self.overflow.remove("confirm-words");
        self.scrolling = None;
        self.confirm = Some(confirm);
    }
}

/// Keep the saved commands in step with a choice the server confirmed.
fn remember(api: &Api, item: &Prepared) {
    for mut old in api.outbox.unresolved() {
        if settles(item, &old) {
            api.outbox.resolve(&old.request_id);
        } else if undoes(item, &old) && !old.outdated {
            old.outdated = true;
            api.outbox.update(&old);
        }
    }
}

/// What a command decides about one thing.
struct Choice {
    thing: String,
    /// What the person chose, for example an account's key.
    decides: Vec<String>,
    /// What the server writes, which can be more. A new key is sent along with
    /// the account's name.
    writes: Vec<String>,
}

/// Whether a new token would end when its project's folder or trust changes.
/// The server keeps those that never touch files.
fn tied(input: &Value) -> bool {
    let free = ["read", "organize", "run", "approve"];
    let mut scopes = input["scopes"].as_array().into_iter().flatten();
    scopes.any(|scope| scope.as_str().is_none_or(|scope| !free.contains(&scope)))
}

/// Commands whose answer opens or shows something, or clears what was typed.
fn shows(item: &Prepared) -> bool {
    [
        THREAD_START.name(),
        TURN_START.name(),
        TURN_STEER.name(),
        QUEUE_ADD.name(),
        TASK_CREATE.name(),
        SUBAGENT_START.name(),
        TURN_RETRY.name(),
        THREAD_FORK.name(),
        THREAD_REWIND.name(),
        REMOTE_THREAD_START.name(),
        REMOTE_TURN_START.name(),
        REMOTE_LOGIN_START.name(),
        CLIENT_ISSUE.name(),
        DEVICE_INVITE.name(),
    ]
    .contains(&item.method.as_str())
}

/// Whether repeating the older command would undo the newer choice. For
/// example, turning tasks on after turning them off.
pub(crate) fn undoes(new: &Prepared, old: &Prepared) -> bool {
    compare(new, old, |now, before| {
        now.decides.iter().any(|part| before.writes.contains(part))
    })
}

/// Whether the newer choice leaves nothing of the older one to wonder about.
pub(crate) fn settles(new: &Prepared, old: &Prepared) -> bool {
    compare(new, old, |now, before| {
        before.decides.iter().all(|part| now.decides.contains(part))
    })
}

fn compare(new: &Prepared, old: &Prepared, by: impl Fn(&Choice, &Choice) -> bool) -> bool {
    new.made > old.made
        && match (choice(new), choice(old)) {
            (Some(now), Some(before)) => now.thing == before.thing && by(&now, &before),
            _ => false,
        }
}

/// Commands that repeat a decision a person can change later. The others
/// happen once, or name the exact state they expect, so the server refuses
/// them when it's gone.
fn choice(item: &Prepared) -> Option<Choice> {
    let input = item.value().ok()?;
    let text = |name: &str| input[name].as_str();
    let given = |name: &str| !input[name].is_null();
    let all = |parts: &[&str]| parts.iter().map(|part| (*part).to_owned()).collect();
    let mut also: Vec<String> = vec![];
    let (thing, decides): (String, Vec<String>) = match item.method.as_str() {
        "account.save" => {
            // A new account has no ID yet, so nothing else can be about it.
            let thing = format!("account {}", text("accountId")?);
            let key = given("credential") || input["clearCredential"] == true;
            also.push("name".into());
            (thing, all(&[if key { "key" } else { "name" }]))
        }
        "account.bind" => (format!("account {}", text("accountId")?), all(&["login"])),
        "account.remove" => {
            let thing = format!("account {}", text("accountId")?);
            (thing, all(&["name", "key", "login"]))
        }
        // The server keeps one invitation, so a newer one ends the last.
        "device.invite" => ("invitation".into(), all(&["value"])),
        // It also ends any invitation, but a newer one says nothing about it.
        "device.revoke" => {
            let device = format!("device {}", text("deviceId")?);
            return Some(Choice {
                thing: "invitation".into(),
                decides: vec!["value".into(), device],
                writes: vec![],
            });
        }
        "extension.enable" | "extension.revoke" => {
            let (project, path) = (text("projectId")?, text("path")?);
            (format!("extension {project} {path}"), all(&["approval"]))
        }
        // An approval names its connection, and a revocation only the ID that
        // came of it. So any revocation counts against an older approval. The
        // other way around is harmless, since IDs are never used again.
        "mcp.register" => {
            also.push("approval".into());
            let name = format!("name {}", text("name")?);
            (format!("tools {}", text("projectId")?), vec![name])
        }
        "mcp.revoke" => {
            let what = format!("{} {}", text("serverId")?, input["tool"]);
            let choice = Choice {
                thing: format!("tools {}", text("projectId")?),
                decides: vec!["approval".into(), what],
                writes: vec![],
            };
            return Some(choice);
        }
        "preferences.set" => {
            // A default model or account only makes sense with its agent.
            let key = text("key")?;
            let with: &[&str] = match key {
                "defaultAgent" => &["defaultModel", "defaultAccountId"],
                "defaultModel" | "defaultAccountId" => &["defaultAgent"],
                _ => &[],
            };
            also.extend(with.iter().map(|part| (*part).to_owned()));
            ("preferences".into(), all(&[key]))
        }
        "project.bind" => (format!("project {}", text("projectId")?), all(&["folder"])),
        "project.update" => (format!("project {}", text("projectId")?), all(&["name"])),
        "queue.update" => {
            let mut parts = vec![];
            if given("prompt") {
                parts.push("prompt");
            }
            if given("attachmentIds") {
                parts.push("files");
            }
            if given("position") {
                parts.push("place");
            }
            (format!("prompt {}", text("queueId")?), all(&parts))
        }
        "queue.remove" => {
            let thing = format!("prompt {}", text("queueId")?);
            (thing, all(&["prompt", "files", "place"]))
        }
        "section.rename" => (format!("section {}", text("sectionId")?), all(&["name"])),
        "section.move" => (format!("section {}", text("sectionId")?), all(&["place"])),
        "section.delete" => {
            let thing = format!("section {}", text("sectionId")?);
            (thing, all(&["name", "place"]))
        }
        "sidebar.group" => ("grouping".into(), all(&["value"])),
        "task.configure" => ("tasks".into(), all(&["value"])),
        "task.pause" => (format!("task {}", text("taskId")?), all(&["paused"])),
        "task.delete" => {
            let thing = format!("task {}", text("taskId")?);
            (thing, all(&["paused", "deleted"]))
        }
        "thread.update" => {
            let mut parts = vec![];
            // Pinning and moving both decide where a conversation is listed.
            if given("pinned") || given("placement") {
                parts.push("place");
            }
            for name in ["archived", "title"] {
                if given(name) {
                    parts.push(name);
                }
            }
            (format!("conversation {}", text("threadId")?), all(&parts))
        }
        _ => return None,
    };
    let writes = decides.iter().cloned().chain(also).collect();
    Some(Choice {
        thing,
        decides,
        writes,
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
