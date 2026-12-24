//! Changed files, Git, checkpoints, worktrees and pull requests.
//!
//! Four views share the panel. "Conversation" shows what one turn changed and
//! can restore a file from it. "Working tree" is the checkout as it is now.
//! "Worktrees" lists the project's managed checkouts. "Pull requests" talks to
//! GitHub through the server.

mod patch;
mod prefs;
mod pulls;
mod restore;
mod review;
mod tree;
mod turns;
mod words;
mod worktrees;

#[cfg(test)]
mod tests;

use crate::{App, Hint, Pane, ui};
use lil_rune_core::{model::Thread, protocol::methods};
use rune::{Cx, El, Tx, col, row};
use rune_kit::{ControlSize, Kit, SegmentedControl, Select, SelectOption, SelectState};
use std::collections::HashMap;

pub const METHODS: &[&str] = &[
    "changes.diff",
    "changes.preview",
    "changes.restore",
    "git.status",
    "git.branch.list",
    "git.branch.create",
    "git.branch.switch",
    "git.stage",
    "git.unstage",
    "git.commit",
    "worktree.list",
    "worktree.remove",
    "pull.list",
    "pull.read",
    "pull.create",
];

/// Below this the four names don't fit side by side.
const TABS_WIDTH: f32 = 420.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum View {
    #[default]
    Conversation,
    Tree,
    Worktrees,
    Pulls,
}

impl View {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Conversation, "Conversation"),
        (Self::Tree, "Working tree"),
        (Self::Worktrees, "Worktrees"),
        (Self::Pulls, "Pull requests"),
    ];
}

/// The checkout that Git and pull request actions work in.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Place {
    pub project: String,
    /// Set when the conversation has a checkout of its own.
    pub thread: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Subject {
    thread: String,
    place: Option<Place>,
}

impl Subject {
    fn of(thread: &Thread) -> Self {
        Self {
            thread: thread.thread_id.clone(),
            place: thread.project_id.clone().map(|project| Place {
                project,
                // Only the project's own folder is addressed without a thread.
                // The server decides about any place this build doesn't know.
                thread: (thread.location.kind != "local").then(|| thread.thread_id.clone()),
            }),
        }
    }
}

#[derive(Default)]
pub struct State {
    /// Tells work started before `forget` apart from work started after it.
    generation: u64,
    view: View,
    menu: SelectState,
    subject: Option<Subject>,
    turns: turns::Turns,
    tree: tree::Tree,
    worktrees: worktrees::Worktrees,
    pulls: pulls::Pulls,
    prefs: prefs::Prefs,
    /// Unsent words, kept per checkout while another conversation is open.
    drafts: HashMap<Place, (tree::Draft, pulls::Draft)>,
}

impl State {
    pub fn forget(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }
}

/// The open conversation's checkout.
fn place(app: &App) -> Option<Place> {
    app.features.changes.subject.as_ref()?.place.clone()
}

/// Whether the panel still shows this checkout.
fn at(app: &App, place: &Place) -> bool {
    let subject = app.features.changes.subject.as_ref();
    subject.and_then(|subject| subject.place.as_ref()) == Some(place)
}

/// Follow the open conversation. Late replies about the last one are dropped.
fn follow(app: &mut App) -> bool {
    let next = app.thread().map(Subject::of);
    let state = &mut app.features.changes;
    if next.is_none() || state.subject == next {
        return next.is_some();
    }
    let old = std::mem::replace(&mut state.subject, next);
    let (old_place, new_place) = (
        old.and_then(|subject| subject.place),
        state.subject.as_ref().and_then(|s| s.place.clone()),
    );
    state.turns = state.turns.next();
    if old_place != new_place {
        let (tree, commit) = state.tree.next();
        let (pulls, request) = state.pulls.next();
        state.tree = tree;
        state.pulls = pulls;
        state.worktrees = state.worktrees.next();
        if let Some(place) = old_place {
            state.drafts.insert(place, (commit, request));
        }
        if let Some((commit, request)) = new_place.and_then(|place| state.drafts.remove(&place)) {
            state.tree.draft = commit;
            state.pulls.draft = request;
        }
    }
    true
}

pub fn refresh(app: &mut App, hint: &Hint) {
    if !app.pane_visible(Pane::Changes) || !follow(app) {
        return;
    }
    let project = app.thread().and_then(|thread| thread.project_id.clone());
    if !hint.touches(project.as_deref()) {
        return;
    }
    let everything = *hint == Hint::Everything;
    match app.features.changes.view {
        View::Conversation => turns::refresh(app, everything),
        View::Tree => tree::refresh(app, everything),
        View::Worktrees => worktrees::load(app),
        // GitHub isn't part of a local change, so only read it again when the
        // person or a new connection asks.
        View::Pulls if everything => pulls::refresh(app),
        View::Pulls => tree::refresh(app, false),
    }
}

pub fn opened(app: &mut App) {
    if !app.pane_visible(Pane::Changes) || !follow(app) {
        return;
    }
    prefs::load(app);
    match app.features.changes.view {
        View::Conversation => turns::refresh(app, true),
        View::Tree => tree::refresh(app, true),
        View::Worktrees => worktrees::load(app),
        View::Pulls => pulls::opened(app),
    }
}

fn choose(app: &mut App, index: usize) {
    if let Some((view, _)) = View::ALL.get(index) {
        app.features.changes.view = *view;
        opened(app);
    }
}

pub fn pane(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let Some(thread) = app.thread() else {
        return ui::empty(
            k,
            "No conversation",
            "Open a conversation to see its changes.",
        );
    };
    let state = &app.features.changes;
    let selected = View::ALL.iter().position(|(view, _)| *view == state.view);
    let names = View::ALL.map(|(_, name)| name);
    let views = if app.panel_width() >= TABS_WIDTH {
        SegmentedControl::new(&names, selected)
            .flat()
            .fit()
            .label("Changes view")
            .on_pick(|app: &mut App, index: usize, _: &mut Tx| choose(app, index))
            .build(k)
            .key("changes-views")
    } else {
        let options = View::ALL
            .iter()
            .enumerate()
            .map(|(index, (_, name))| SelectOption::new(index.to_string(), *name));
        let current = selected.unwrap_or_default().to_string();
        Select::options("changes-view", options)
            .label("Changes view")
            .control_size(ControlSize::Regular)
            .current(Some(&current))
            .open_state(&state.menu, |app: &mut App| &mut app.features.changes.menu)
            .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                choose(app, id.parse().unwrap_or_default());
            })
            .build(k, layer)
    };
    let body = if state.subject.as_ref().map(|s| &s.thread) != Some(&thread.thread_id) {
        ui::loading(k, "Loading changes")
    } else {
        match state.view {
            View::Conversation => turns::view(app, thread, k, layer),
            View::Tree => match unavailable(app, thread) {
                Some((title, detail)) => ui::empty(k, title, detail),
                None => tree::view(app, k, layer),
            },
            View::Worktrees => worktrees::view(app, thread, k),
            View::Pulls => match unavailable(app, thread) {
                Some((title, detail)) => ui::empty(k, title, detail),
                None => pulls::view(app, k, layer),
            },
        }
    };
    // The conversation list belongs to another feature and can arrive or move
    // on after this panel opened. A new key mounts again and reloads.
    let status = ui::status(k, &thread.status).0;
    let watch = format!("{}/{}/{status}", thread.thread_id, thread.turn_id);
    col()
        .key("changes")
        .w_full()
        .h_full()
        .child(row().w_full().px(10.0).pb(8.0).child(views))
        .child(
            col()
                .key(watch)
                .h(0.0)
                .a11y_hidden()
                .on_mount(|app: &mut App, _: &mut Tx| opened(app)),
        )
        .child(
            body.key(format!("view-{:?}", state.view))
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .min_w(0.0),
        )
}

/// Why this conversation has no checkout to work in from here.
fn unavailable(app: &App, thread: &Thread) -> Option<(&'static str, &'static str)> {
    let Some(project) = thread.project_id.as_deref() else {
        return Some((
            "No project",
            "This conversation isn’t in a project, so there are no files or branches to show.",
        ));
    };
    if thread.imported.is_some() {
        return Some((
            "Imported conversation",
            "Only its messages were imported. Start a conversation in the project to work with its files.",
        ));
    }
    if !app.owns(thread) {
        return Some((
            "On another computer",
            "This conversation runs on another computer. Open Lil Code there to work with its files.",
        ));
    }
    if !app.allows(methods::GIT_STATUS, Some(project)) {
        return Some((
            "Not permitted",
            "This connection can’t use Git in this project. Connect with a token that allows it.",
        ));
    }
    None
}

impl State {
    /// Drop what was typed for the last server.
    pub fn leave(&mut self) {
        self.forget();
    }
}

/// Typed text that only this window holds.
pub fn unsaved(_app: &App) -> Vec<String> {
    vec![]
}
