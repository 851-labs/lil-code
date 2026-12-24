//! Changed files, Git, checkpoints, worktrees and pull requests.
//!
//! Four views share the panel. "Conversation" shows what one turn changed and
//! can restore a file from it. "Working tree" is the checkout as it is now.
//! "Worktrees" lists the project's managed checkouts. "Pull requests" talks to
//! GitHub through the server.

mod access;
mod patch;
mod prefs;
mod pulls;
mod restore;
mod review;
mod tree;
mod turns;
mod words;
mod worktrees;
mod writes;

#[cfg(test)]
mod tests;

use crate::ui::Marked as _;
use crate::{App, Hint, Pane, ui};
use lil_rune_core::{Prepared, model::Thread, protocol::methods};
use rune::{Cx, El, Tx, col, row};
use rune_kit::{ControlSize, Kit, SegmentedControl, Select, SelectOption, SelectState};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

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
    /// None while a new conversation is being written.
    thread: Option<String>,
    place: Option<Place>,
}

impl Subject {
    fn of(thread: &Thread) -> Self {
        Self {
            thread: Some(thread.thread_id.clone()),
            place: thread.project_id.clone().map(|project| Place {
                project,
                // Only the project's own folder is addressed without a thread.
                // The server decides about any place this build doesn't know.
                thread: (thread.location.kind != "local").then(|| thread.thread_id.clone()),
            }),
        }
    }

    /// What's on screen: a conversation, or the project chosen for a new one.
    fn current(app: &App) -> Option<Self> {
        if let Some(thread) = app.thread() {
            return Some(Self::of(thread));
        }
        let project = app.on_project()?.to_owned();
        Some(Self {
            thread: None,
            place: Some(Place {
                project,
                thread: None,
            }),
        })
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
    /// Unsent words, kept per checkout while it isn't the open one.
    drafts: HashMap<Place, (tree::Draft, pulls::Draft)>,
    /// Projects whose access ended, until the person continues.
    halted: HashSet<String>,
    /// Changes asked for and not answered yet, whatever is on screen.
    sending: Vec<writes::Write>,
}

impl State {
    /// Drop everything the server sent. What the person typed stays, and
    /// comes back only in the checkout it was typed for.
    pub fn forget(&mut self) {
        self.pulls.pause();
        self.stash();
        *self = Self {
            generation: self.generation + 1,
            view: self.view,
            drafts: std::mem::take(&mut self.drafts),
            ..Self::default()
        };
    }

    /// Drop what was typed for the last server.
    pub fn leave(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Self::default()
        };
    }

    /// Put away the open checkout and what was typed for it.
    fn stash(&mut self) {
        let (tree, commit) = self.tree.next();
        let (pulls, request) = self.pulls.next();
        self.tree = tree;
        self.pulls = pulls;
        self.worktrees = self.worktrees.next();
        if let Some(place) = self.subject.take().and_then(|subject| subject.place) {
            self.drafts.insert(place, (commit, request));
        }
    }

    /// Drop what the open checkout showed, but stay in it.
    fn unload(&mut self) {
        let (tree, commit) = self.tree.next();
        self.tree = tree;
        self.tree.draft = commit;
        self.worktrees = self.worktrees.next();
        self.turns.restore = None;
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
    let next = Subject::current(app);
    let state = &mut app.features.changes;
    if next.is_none() || state.subject == next {
        return next.is_some();
    }
    let place = |subject: &Option<Subject>| subject.as_ref().and_then(|s| s.place.clone());
    let (old, new) = (place(&state.subject), place(&next));
    state.turns = state.turns.next();
    if old != new {
        state.stash();
        if let Some((commit, request)) = new.and_then(|place| state.drafts.remove(&place)) {
            state.tree.draft = commit;
            state.pulls.restore(request);
        }
        state.tree.prefill(&state.prefs.saved);
    }
    state.subject = next;
    true
}

/// Change what was typed for a checkout, on screen or put away.
fn typed(app: &mut App, place: &Place, change: impl FnOnce(&mut tree::Draft, &mut pulls::Draft)) {
    let here = at(app, place);
    let state = &mut app.features.changes;
    if here {
        change(&mut state.tree.draft, &mut state.pulls.draft);
    } else if let Some((commit, request)) = state.drafts.get_mut(place) {
        change(commit, request);
    }
}

/// The checkout a command was for.
fn meant(input: &Value) -> Option<Place> {
    let text = |name: &str| input[name].as_str().map(str::to_owned);
    Some(Place {
        project: text("projectId")?,
        thread: text("threadId"),
    })
}

/// The server did this after all. Its first answer was lost.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    pulls::resumed(app, item, value);
    review::resumed(app, item);
    tree::resumed(app, item);
    restore::resumed(app, item);
}

pub fn refresh(app: &mut App, hint: &Hint) {
    if !app.pane_visible(Pane::Changes) || !follow(app) {
        return;
    }
    let project = app.on_project().map(str::to_owned);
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
    let thread = app.thread();
    if !app.paneled() {
        return ui::empty(
            k,
            "No conversation",
            "Open a conversation to see its changes.",
        );
    }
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
            .marked(k)
            .label("Changes view")
            .control_size(ControlSize::Regular)
            .current(Some(&current))
            .open_state(&state.menu, |app: &mut App| &mut app.features.changes.menu)
            .on_choose(|app: &mut App, id: &str, _: &mut Tx| {
                choose(app, id.parse().unwrap_or_default());
            })
            .build(k, layer)
    };
    let mut ended = access::view(app, k);
    let body = if state.subject != Subject::current(app) {
        ui::loading(k, "Loading changes")
    } else {
        match state.view {
            View::Conversation => match thread {
                Some(thread) => turns::view(app, thread, k, layer),
                None => ui::empty(
                    k,
                    "No changes yet",
                    "They appear here after the first turn. Working tree shows what’s in the folder now.",
                ),
            },
            View::Tree => match unavailable(app, thread) {
                Some((title, detail)) => ui::empty(k, title, detail),
                None if ended.is_some() => col(),
                None => tree::view(app, k, layer),
            },
            View::Worktrees if ended.is_some() => col(),
            View::Worktrees => worktrees::view(app, thread, k),
            View::Pulls => match unavailable(app, thread) {
                Some((title, detail)) => ui::empty(k, title, detail),
                None => pulls::view(app, k, layer),
            },
        }
    };
    if thread.is_some_and(|thread| thread.imported.is_some() || !app.owns(thread)) {
        ended = None;
    }
    // The conversation list belongs to another feature and can arrive or move
    // on after this panel opened. A new key mounts again and reloads.
    let watch = thread.map_or_else(
        || format!("new/{}", app.on_project().unwrap_or_default()),
        |thread| {
            let status = ui::status(k, &thread.status).0;
            format!("{}/{}/{status}", thread.thread_id, thread.turn_id)
        },
    );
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
        .children(ended.map(|note| note.key("ended")))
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
fn unavailable(app: &App, thread: Option<&Thread>) -> Option<(&'static str, &'static str)> {
    let Some(project) = app.on_project() else {
        return Some((
            "No project",
            "This conversation isn’t in a project, so there are no files or branches to show.",
        ));
    };
    if thread.is_some_and(|thread| thread.imported.is_some()) {
        return Some((
            "Imported conversation",
            "Only its messages were imported. Start a conversation in the project to work with its files.",
        ));
    }
    if thread.is_some_and(|thread| !app.owns(thread)) {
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

/// Typed text that only this window holds.
pub fn unsaved(app: &App) -> Vec<String> {
    let state = &app.features.changes;
    let here = (&state.tree.draft, &state.pulls.draft);
    let away = state
        .drafts
        .values()
        .map(|(commit, request)| (commit, request));
    let mut counts = [
        (0, "a commit message", "commit messages"),
        (0, "a commit author", "commit authors"),
        (0, "a branch name", "branch names"),
        (0, "a pull request", "pull requests"),
    ];
    for (commit, request) in std::iter::once(here).chain(away) {
        let typed = [
            !commit.message.text.trim().is_empty(),
            commit.author_typed(&state.prefs.saved),
            commit.branch_typed(),
            request.typed(),
        ];
        for (count, typed) in counts.iter_mut().zip(typed) {
            count.0 += usize::from(typed);
        }
    }
    let words = |(count, one, many): (usize, &str, &str)| match count {
        0 => None,
        1 => Some(one.to_owned()),
        more => Some(format!("{more} {many}")),
    };
    counts.into_iter().filter_map(words).collect()
}
