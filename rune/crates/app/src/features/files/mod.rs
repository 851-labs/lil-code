//! Browse, search, preview and edit project files.
//!
//! The server addresses one checkout at a time: a project's folder, or the
//! worktree a conversation runs in. Paths are relative to it. `file.watch`
//! compares one text file with a known version and answers at once, so the
//! watch here is a paced poll that stops when nobody is looking.

mod browse;
mod doc;
mod search;
#[cfg(test)]
mod tests;
mod view;

use crate::{App, Hint, Pane};
use lil_rune_core::{Failure, protocol::methods::FILE_LIST};
use rune::{Cx, El};
use rune_kit::Kit;
use std::{collections::HashMap, time::Duration};
use tokio::task::AbortHandle;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "file.list",
    "file.read",
    "file.search",
    "file.write",
    "file.watch",
];

/// Hints can arrive many times a second while an agent works.
const SETTLE: Duration = Duration::from_millis(500);

/// The folder the server resolves paths against.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Checkout {
    project: String,
    /// Set for a worktree. A local conversation uses the project's folder.
    thread: Option<String>,
}

/// Why the open conversation has no files to show here.
#[derive(Debug, PartialEq, Eq)]
enum Block {
    NoProject,
    /// This connection lacks the scope, or the server lacks the method.
    Denied(Failure),
    /// The project has no folder on this device.
    NoFolder,
    Untrusted,
    /// The worktree belongs to another device.
    Elsewhere,
    /// The worktree isn't ready or was removed.
    NoWorktree,
    /// A kind of location this build doesn't know.
    Unknown(String),
}

#[derive(Default)]
pub struct State {
    checkout: Option<Checkout>,
    /// Access ended. Nothing is requested again until the person asks.
    halted: Option<Failure>,
    browse: browse::Browse,
    search: search::Search,
    doc: Option<doc::Doc>,
    reads: doc::Reads,
    sheet: doc::Sheet,
    /// Unsaved edits left in other checkouts, or in any when access ended.
    parked: HashMap<Checkout, doc::Doc>,
    /// What someone was looking for when the connection ended, and where.
    sought: Option<(Checkout, search::Search)>,
    refresh: Option<Timer>,
    /// How tall the editor's area is. The editor scrolls inside itself.
    room: f32,
    clock: u64,
}

impl State {
    /// Drop everything loaded from a server. Unsaved edits wait with the
    /// checkout they were typed in.
    pub fn forget(&mut self) {
        let mut parked = std::mem::take(&mut self.parked);
        let sought = match &self.checkout {
            Some(checkout) => Some((checkout.clone(), self.search.asked())),
            None => self.sought.take(),
        };
        if let (Some(checkout), Some(doc)) = (self.checkout.take(), self.doc.take()) {
            parked.insert(checkout, doc);
        }
        parked.retain(|_, doc| doc.part());
        *self = Self {
            parked,
            sought,
            ..self.blank()
        };
    }

    /// Drop what was typed for the last server too.
    pub fn leave(&mut self) {
        *self = self.blank();
    }

    fn blank(&self) -> Self {
        // The clock keeps counting so an old timer never matches a new one.
        Self {
            clock: self.clock,
            room: self.room,
            ..Self::default()
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }
}

/// Files with edits that aren't saved.
pub fn edited(app: &App) -> Vec<&str> {
    let state = &app.features.files;
    let docs = state.doc.iter().chain(state.parked.values());
    docs.filter(|doc| doc.dirty())
        .map(|doc| doc.path.as_str())
        .collect()
}

/// Typed text that only this window holds.
pub fn unsaved(app: &App) -> Vec<String> {
    let name = |path: &str| crate::ui::visible(browse::name(path));
    let files = match edited(app).as_slice() {
        [] => return vec![],
        [one] => name(one),
        [one, two] => format!("{} and {}", name(one), name(two)),
        [one, rest @ ..] => format!("{} and {} other files", name(one), rest.len()),
    };
    vec![format!("unsaved edits to {files}")]
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    doc::track(app);
    let project = app.on_project();
    if !app.pane_visible(Pane::Files) || !hint.touches(project) {
        return;
    }
    settle(app);
    if app.features.files.refresh.is_none() {
        arm(app, |state| &mut state.refresh, SETTLE, reload);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    if app.pane_visible(Pane::Files) {
        settle(app);
        reload(app);
    } else {
        doc::unwatch(app);
        app.features.files.refresh = None;
    }
}

/// The Files panel.
pub fn pane(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    view::pane(app, k, cx, layer)
}

/// Which checkout is on screen, or why there isn't one.
fn place(app: &App) -> Result<Checkout, Block> {
    let project = app.on_project().ok_or(Block::NoProject)?.to_owned();
    let api = app.api.as_ref().ok_or(Block::Denied(Failure::Offline))?;
    api.permits(FILE_LIST, Some(&project))
        .map_err(Block::Denied)?;
    // An unlisted project may still be loading. The server has the last word.
    if let Some(view) = app.project(&project) {
        if view.path.is_none() {
            return Err(Block::NoFolder);
        }
        if !view.trusted {
            return Err(Block::Untrusted);
        }
    }
    // A new conversation has no copy of its own yet.
    let Some(thread) = app.thread() else {
        return Ok(Checkout {
            project,
            thread: None,
        });
    };
    let worktree = match thread.location.kind.as_str() {
        "local" => None,
        "newWorktree" if !app.owns(thread) => return Err(Block::Elsewhere),
        "newWorktree" if thread.path.is_none() => return Err(Block::NoWorktree),
        "newWorktree" => Some(thread.thread_id.clone()),
        kind => return Err(Block::Unknown(kind.into())),
    };
    Ok(Checkout {
        project,
        thread: worktree,
    })
}

/// Follow the open conversation's checkout. Safe to call at any time: it
/// only sends something when the checkout changed or was never loaded.
fn settle(app: &mut App) {
    if !app.pane_visible(Pane::Files) {
        return;
    }
    let Ok(checkout) = place(app) else { return };
    doc::track(app);
    let state = &mut app.features.files;
    if state.checkout.as_ref() != Some(&checkout) {
        let kept = state.doc.take().filter(doc::Doc::held);
        let notice = kept.as_ref().filter(|doc| doc.dirty()).map(|doc| {
            format!(
                "Your unsaved edits to {} are kept with that folder.",
                doc.title()
            )
        });
        if let (Some(doc), Some(from)) = (kept, state.checkout.take()) {
            state.parked.insert(from, doc);
        }
        state.halted = None;
        state.browse.reset();
        state.search.reset();
        state.reads.reset();
        state.doc = state.parked.remove(&checkout);
        if let Some((_, search)) = state.sought.take().filter(|(at, _)| *at == checkout) {
            state.search = search;
        }
        state.checkout = Some(checkout);
        if let Some(words) = notice {
            app.notify(words);
        }
    }
    if app.features.files.browse.untouched() {
        reload(app);
    }
    doc::watch(app);
}

/// Load what's visible again: the open folders, a search and the open file.
fn reload(app: &mut App) {
    if !ready(app) {
        return;
    }
    browse::reload(app);
    search::again(app);
    doc::check(app);
}

/// Whether requests may be sent for the panel now.
fn ready(app: &App) -> bool {
    let state = &app.features.files;
    app.pane_visible(Pane::Files)
        && state.halted.is_none()
        && state.checkout.is_some()
        && place(app).ok() == state.checkout
}

/// Stop asking after a token stopped working. Asking again could renew
/// access the owner took away, so that waits for a press.
fn halt(app: &mut App, failure: &Failure) -> bool {
    if failure.revoked() {
        app.features.files.halted = Some(failure.clone());
        doc::unwatch(app);
    }
    failure.revoked()
}

/// The person chose to go on after access ended. The server deletes a
/// project's tokens when its folder or trust changes, so asking again with
/// the old ones can't work.
fn resume(app: &mut App) {
    let state = &mut app.features.files;
    state.halted = None;
    if let Some(checkout) = state.checkout.clone() {
        app.renew_project(&checkout.project);
    }
    reload(app);
}

/// Work scheduled for later. Dropping it cancels it.
struct Timer {
    id: u64,
    task: AbortHandle,
}

impl Drop for Timer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Run something later unless the slot is cleared or armed again first.
fn arm(
    app: &mut App,
    slot: fn(&mut State) -> &mut Option<Timer>,
    wait: Duration,
    run: fn(&mut App),
) {
    let id = app.features.files.tick();
    let task = app.link.run(
        async move { tokio::time::sleep(wait).await },
        move |app, ()| {
            let timer = slot(&mut app.features.files);
            if timer.as_ref().is_some_and(|timer| timer.id == id) {
                *timer = None;
                run(app);
            }
        },
    );
    *slot(&mut app.features.files) = Some(Timer { id, task });
}
