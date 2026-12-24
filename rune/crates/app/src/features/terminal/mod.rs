//! A native shell in a trusted project.

mod draw;
mod input;
mod keys;
mod lines;
mod screen;
mod session;
#[cfg(test)]
mod tests;
mod view;

use crate::{App, Hint, Pane, app::Confirm};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::Thread,
    protocol::{
        Ack, CloseTerminal, ListTerminals, OpenTerminal, Terminal,
        methods::{TERMINAL_CLOSE, TERMINAL_LIST, TERMINAL_OPEN},
    },
};
use rune::PointerPress;
use screen::Size;
use session::{Session, Shell, Shells};
use std::collections::{HashMap, HashSet};

pub use input::{WINDOW, on_ime, pull};
pub use view::pane;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "terminal.open",
    "terminal.list",
    "terminal.read",
    "terminal.input",
    "terminal.resize",
    "terminal.close",
];

/// Until the panel has been measured.
const START: Size = Size {
    columns: 80,
    rows: 24,
};

#[derive(Default)]
pub struct State {
    /// Survives `forget`, so timers from an earlier connection do nothing.
    run: u64,
    /// Projects the person agreed to run shells in, for this connection only,
    /// and the folder each had then.
    consent: HashMap<String, Option<String>>,
    /// The project and conversation the panel last loaded for.
    subject: Option<(String, Option<String>)>,
    gate: Gate,
    loaded: bool,
    failure: Option<Failure>,
    shells: Vec<Shell>,
    /// Names stay put while other terminals come and go.
    numbers: HashMap<String, usize>,
    selected: Option<String>,
    sessions: HashMap<String, Session>,
    /// Projects a terminal is opening in.
    opening: HashSet<String>,
    /// The person just agreed, so open a shell if there turns out to be none.
    first: bool,
    /// Why the last open or close in this project didn't happen.
    refused: Option<Failure>,
    closing: HashSet<String>,
    /// The grid that fits the panel.
    size: Option<Size>,
    /// Put the keyboard in the terminal when it appears.
    wants_focus: bool,
    focused: bool,
    menu: Option<Menu>,
    option_is_meta: bool,
    /// What an input method is composing.
    composing: String,
    /// A selection being dragged past an edge.
    pull: Option<input::Pull>,
    /// Wheel travel that hasn't made a whole line yet.
    wheel: f32,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Button,
    At(PointerPress),
}

impl State {
    /// Drop everything loaded from a server.
    pub fn forget(&mut self) {
        *self = Self {
            run: self.run + 1,
            option_is_meta: self.option_is_meta,
            ..Self::default()
        };
    }

    fn name(&self, id: &str) -> String {
        match self.numbers.get(id) {
            Some(number) => format!("Terminal {number}"),
            None => "Terminal".into(),
        }
    }

    /// The freshest description of a terminal.
    fn shell(&self, id: &str) -> Option<&Shell> {
        let listed = || self.shells.iter().find(|shell| shell.terminal_id == id);
        match self.sessions.get(id) {
            Some(session) if session.loaded => Some(&session.shell),
            _ => listed(),
        }
    }

    fn current(&self) -> Option<(&str, &Session)> {
        let id = self.selected.as_deref()?;
        Some((id, self.sessions.get(id)?))
    }
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    let project = app.on_project().map(str::to_owned);
    if app.pane_visible(Pane::Terminal) && hint.touches(project.as_deref()) {
        shown(app);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    app.features.terminal.menu = None;
    if app.pane_visible(Pane::Terminal) {
        shown(app);
    }
}

/// The panel is on screen. Load its list and pick up reading again.
fn shown(app: &mut App) {
    let thread = app.thread_id().map(str::to_owned);
    let subject = project(app).map(|project| (project, thread));
    let state = &mut app.features.terminal;
    if state.subject != subject {
        let project =
            |subject: &Option<(String, Option<String>)>| subject.as_ref().map(|s| s.0.clone());
        if project(&state.subject) != project(&subject) {
            state.gate.reset();
            state.loaded = false;
            state.first = false;
            state.shells.clear();
        }
        state.subject = subject;
        state.selected = None;
        state.failure = None;
        state.refused = None;
        state.composing.clear();
        choose(app);
    }
    list(app);
    if let Some(id) = app.features.terminal.selected.clone() {
        session::wake(app, &id);
    }
}

/// Go on after a problem, because the person asked. The server ends a
/// project's access when its folder or trust changes, so ask about shells there
/// again before asking the server for access.
fn resume(app: &mut App) {
    let ended = renew(app);
    let state = &mut app.features.terminal;
    let selected = state.selected.clone();
    if ended {
        let subject = state.subject.as_ref();
        if let Some(project) = subject.map(|subject| subject.0.clone()) {
            state.consent.remove(&project);
        }
        if let Some(id) = selected {
            session::reload(app, &id);
        }
    }
    shown(app);
}

/// Whether the server ended this project's access.
fn ended(state: &State) -> bool {
    let session = state
        .selected
        .as_ref()
        .and_then(|id| state.sessions.get(id));
    [&state.failure, &state.refused]
        .into_iter()
        .chain(session.iter().flat_map(|s| [&s.failure, &s.input_failure]))
        .flatten()
        .any(Failure::revoked)
}

/// Ask for access from now on, if it ended. Only a person's press comes here.
fn renew(app: &mut App) -> bool {
    let state = &mut app.features.terminal;
    let ended = ended(state);
    if ended {
        (state.failure, state.refused) = (None, None);
        // The old list came with the access that ended.
        state.loaded = false;
        if let Some(project) = project(app) {
            app.renew_project(&project);
        }
    }
    ended
}

/// The project list changed. Agreeing to shells in a trusted folder says
/// nothing about another folder, or about this one after trust was withdrawn.
pub fn reconsider(app: &mut App) {
    let projects = &app.shared.projects;
    app.features.terminal.consent.retain(|id, path| {
        projects
            .iter()
            .any(|project| project.project_id == *id && project.trusted && project.path == *path)
    });
}

fn project(app: &App) -> Option<String> {
    app.on_project().map(str::to_owned)
}

/// Whether this terminal is the one on screen.
fn showing(app: &App, id: &str) -> bool {
    let state = &app.features.terminal;
    app.pane_visible(Pane::Terminal)
        && state.selected.as_deref() == Some(id)
        && project(app).is_some_and(|project| {
            state.consent.contains_key(&project)
                && state
                    .sessions
                    .get(id)
                    .is_some_and(|session| session.shell.project_id == project)
        })
}

// The list

fn list(app: &mut App) {
    let Some(project) = project(app) else {
        return;
    };
    // Even listing takes a token that can open shells, so agree to that first.
    let agreed = app.features.terminal.consent.contains_key(&project);
    if !agreed || !app.allows(TERMINAL_LIST, Some(&project)) {
        return;
    }
    let Some(ticket) = app.features.terminal.gate.begin() else {
        return;
    };
    let input = ListTerminals {
        project_id: Some(project.clone()),
    };
    app.load(
        TERMINAL_LIST,
        input,
        Some(&project),
        move |app, result: Result<Shells, _>| {
            let state = &mut app.features.terminal;
            let Some(again) = state.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(shells) => listed(app, shells.terminals),
                Err(failure) => (state.failure, state.first) = (Some(failure), false),
            }
            if again {
                list(app);
            }
        },
    );
}

fn listed(app: &mut App, shells: Vec<Shell>) {
    let state = &mut app.features.terminal;
    (state.loaded, state.failure) = (true, None);
    // The list answers an unclear open or close.
    state.refused.take_if(|failure| failure.uncertain());
    let live: HashSet<&str> = shells.iter().map(|s| s.terminal_id.as_str()).collect();
    let project = state.subject.as_ref().map(|subject| subject.0.clone());
    state.sessions.retain(|id, session| {
        Some(&session.shell.project_id) != project.as_ref() || live.contains(id.as_str())
    });
    let lost = state
        .selected
        .take_if(|id| !live.contains(id.as_str()))
        .filter(|id| !state.closing.contains(id))
        .map(|id| state.name(&id));
    state.shells = shells;
    for index in 0..state.shells.len() {
        number(state, index);
    }
    if let Some(name) = lost {
        app.notify(format!("{name} was closed elsewhere."));
    }
    choose(app);
    let state = &mut app.features.terminal;
    if std::mem::take(&mut state.first) && state.shells.is_empty() {
        open(app);
    }
}

fn number(state: &mut State, index: usize) {
    let id = &state.shells[index].terminal_id;
    if state.numbers.contains_key(id) {
        return;
    }
    let taken: HashSet<usize> = state
        .shells
        .iter()
        .filter_map(|shell| state.numbers.get(&shell.terminal_id).copied())
        .collect();
    let next = (1..).find(|number| !taken.contains(number)).unwrap_or(1);
    state.numbers.insert(id.clone(), next);
}

/// Show something when nothing is selected, this conversation's own first.
fn choose(app: &mut App) {
    let state = &app.features.terminal;
    if state.selected.is_some() {
        return;
    }
    let thread = app.thread_id();
    let first = state
        .shells
        .iter()
        .min_by_key(|shell| (place(shell, thread), !shell.running))
        .map(|shell| shell.terminal_id.clone());
    if let Some(id) = first {
        select(app, &id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Here,
    Project,
    Elsewhere,
}

fn place(shell: &Shell, thread: Option<&str>) -> Place {
    match &shell.thread_id {
        Some(id) if Some(id.as_str()) == thread => Place::Here,
        Some(_) => Place::Elsewhere,
        None => Place::Project,
    }
}

fn select(app: &mut App, id: &str) {
    let state = &mut app.features.terminal;
    if state.selected.as_deref() != Some(id) {
        state.composing.clear();
        state.wheel = 0.0;
    }
    state.selected = Some(id.into());
    let shell = state.shells.iter().find(|shell| shell.terminal_id == id);
    if !state.sessions.contains_key(id)
        && let Some(shell) = shell
    {
        state
            .sessions
            .insert(id.into(), Session::new(shell.clone()));
    }
    session::wake(app, id);
}

/// The server no longer has it.
fn gone(app: &mut App, id: &str) {
    if let Some(session) = app.features.terminal.sessions.get_mut(id) {
        session.failure = Some(Failure::Rejected {
            status: 404,
            code: "not_found".into(),
            message: "This terminal is no longer open.".into(),
        });
        session.retrying = false;
    }
    list(app);
}

// Opening and closing

/// The folder a new terminal starts in. A conversation without a working copy
/// on this server, or one another device runs, uses the project's own folder.
fn folder(app: &App) -> Option<String> {
    let usable =
        |thread: &&Thread| app.owns(thread) && thread.imported.is_none() && thread.path.is_some();
    app.thread()
        .filter(usable)
        .map(|thread| thread.thread_id.clone())
}

/// The connection ends. Input that wasn't answered may have run or not.
pub fn ending(app: &mut App) {
    let mut sessions = app.features.terminal.sessions.values();
    if sessions.any(session::Session::unanswered) {
        app.notify("The connection ended before a terminal confirmed what you typed. Check it.");
    }
}

/// The person agreed to shells in this project. Show the ones it has, or open
/// the first.
fn agree(app: &mut App) {
    let Some(id) = project(app) else {
        return;
    };
    let path = app.project(&id).and_then(|project| project.path.clone());
    renew(app);
    let state = &mut app.features.terminal;
    state.consent.insert(id, path);
    (state.wants_focus, state.first, state.loaded) = (true, true, false);
    state.gate.reset();
    shown(app);
}

/// Say why something didn't happen, beside the project it was for.
fn refuse(app: &mut App, owner: &str, action: &str, failure: Failure) {
    if project(app).as_deref() == Some(owner) {
        app.features.terminal.refused = Some(failure);
        return;
    }
    let name = app
        .project(owner)
        .map_or("another project".into(), |p| crate::ui::visible(&p.name));
    app.notify(format!("{action} in {name}: {failure}"));
}

fn open(app: &mut App) {
    let Some(project) = project(app) else {
        return;
    };
    let state = &app.features.terminal;
    let ready = state.consent.contains_key(&project)
        && !state.opening.contains(&project)
        && app.project(&project).is_some_and(|project| project.trusted)
        && app.allows(TERMINAL_OPEN, Some(&project));
    if !ready {
        return;
    }
    let size = state.size.unwrap_or(START);
    let input = OpenTerminal {
        request_id: fresh_id(),
        project_id: project.clone(),
        thread_id: folder(app),
        columns: size.columns,
        rows: size.rows,
    };
    let state = &mut app.features.terminal;
    state.opening.insert(project.clone());
    state.refused = None;
    let owner = project.clone();
    app.send(
        TERMINAL_OPEN,
        input,
        Some(&project),
        "Open a terminal",
        move |app, result: Result<Terminal, _>| {
            app.features.terminal.opening.remove(&owner);
            match result {
                Ok(terminal) => added(app, &owner, terminal),
                Err(failure) => refuse(app, &owner, "Open a terminal", failure),
            }
            // An unclear outcome shows itself here, before anyone opens another.
            list(app);
        },
    );
}

fn added(app: &mut App, owner: &str, terminal: Terminal) {
    if project(app).as_deref() != Some(owner) {
        return;
    }
    let state = &mut app.features.terminal;
    // A list read that started earlier wouldn't have it.
    state.gate.reset();
    let id = terminal.terminal_id.clone();
    if !state.shells.iter().any(|shell| shell.terminal_id == id) {
        state.shells.push(Shell {
            terminal_id: terminal.terminal_id,
            project_id: terminal.project_id,
            thread_id: terminal.thread_id,
            columns: terminal.columns,
            rows: terminal.rows,
            running: terminal.running,
            exit_code: terminal.exit_code.map(Into::into),
            exit_signal: terminal.exit_signal.map(Into::into),
            cursor: terminal.cursor,
        });
        number(state, state.shells.len() - 1);
    }
    state.wants_focus = true;
    select(app, &id);
}

/// Close a terminal, asking first while its shell runs. The server can't say
/// whether a command is running inside it, so every live shell gets the question.
fn close(app: &mut App, id: &str) {
    let state = &app.features.terminal;
    let Some(shell) = state.shell(id) else {
        return;
    };
    if state.closing.contains(id) || !app.allows(TERMINAL_CLOSE, Some(&shell.project_id)) {
        return;
    }
    if !shell.running {
        return finish(app, id);
    }
    let full = state
        .sessions
        .get(id)
        .is_some_and(|session| session.screen.alternate());
    let body = if full {
        "A full-screen program is open in it. Closing stops that program and anything else the shell started. Unsaved work is lost."
    } else {
        "Its shell is still running. Closing stops the shell and any command in it."
    };
    let (title, id) = (format!("Close {}?", state.name(id)), id.to_owned());
    app.ask(Confirm {
        title,
        body: body.into(),
        action: "Close terminal".into(),
        danger: true,
        run: Box::new(move |app| finish(app, &id)),
    });
}

fn finish(app: &mut App, id: &str) {
    let Some(shell) = app.features.terminal.shell(id) else {
        return;
    };
    let project = shell.project_id.clone();
    let label = format!("Close {}", app.features.terminal.name(id));
    app.features.terminal.refused = None;
    app.features.terminal.closing.insert(id.into());
    let input = CloseTerminal {
        request_id: fresh_id(),
        terminal_id: id.into(),
    };
    let (id, owner, action) = (id.to_owned(), project.clone(), label.clone());
    app.send(
        TERMINAL_CLOSE,
        input,
        Some(&project),
        label,
        move |app, result: Result<Ack, _>| {
            let closed = match result {
                Ok(_) => true,
                Err(failure) if failure.is("not_found") => true,
                Err(failure) => {
                    refuse(app, &owner, &action, failure);
                    false
                }
            };
            if closed {
                removed(app, &id);
            }
            app.features.terminal.closing.remove(&id);
            list(app);
        },
    );
}

fn removed(app: &mut App, id: &str) {
    let state = &mut app.features.terminal;
    state.gate.reset();
    let at = state.shells.iter().position(|s| s.terminal_id == id);
    state.shells.retain(|shell| shell.terminal_id != id);
    state.sessions.remove(id);
    state.numbers.remove(id);
    if state.selected.as_deref() == Some(id) {
        state.selected = None;
        state.wants_focus = true;
        // Its neighbor, as closing a tab does everywhere.
        let next = at.and_then(|at| state.shells.get(at).or(state.shells.last()));
        if let Some(next) = next.map(|shell| shell.terminal_id.clone()) {
            select(app, &next);
        } else {
            app.follow = Some(("term-first".into(), &["terminal"]));
        }
    }
}
