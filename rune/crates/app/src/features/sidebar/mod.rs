//! The conversation list, sections, search and projects.

pub(crate) mod actions;
mod column;
mod load;
mod menu;
mod order;
mod projects;
mod sent;
#[cfg(test)]
mod tests;

use crate::{App, Hint, Route, Section, ui};
use actions::{Edit, Mark, Subject};
pub use column::listed;
use lil_rune_core::Failure;
use order::{Group, Row};
pub use projects::choice;
use rune::{Cx, El, TextEdit, col, row};
use rune_kit::{ButtonVariant, Kit};
use std::collections::HashSet;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "thread.list",
    "thread.update",
    "sidebar.read",
    "sidebar.group",
    "section.create",
    "section.rename",
    "section.move",
    "section.delete",
    "project.list",
    "project.register",
    "project.bind",
    "project.update",
];

#[derive(Default)]
pub struct State {
    loads: load::Loads,
    /// The list as drawn. Rebuilt when its data, search or closed groups
    /// change, so thousands of rows cost nothing on other frames.
    rows: Vec<Row>,
    /// Changes with `rows`, so the list knows when its keys may have moved.
    version: u64,
    search: TextEdit,
    /// Groups the person opened or closed, away from how they start.
    flipped: HashSet<Group>,
    menu: Option<menu::Open>,
    edit: Option<Edit>,
    /// The words in the open editor.
    draft: TextEdit,
    /// Names typed for something else, until its editor opens again.
    parked: Vec<(Edit, TextEdit)>,
    /// The editor to open again after reconnecting.
    resume: Option<Subject>,
    /// A lost reply was just settled. The lists that show what happened are
    /// still being read.
    settling: bool,
    /// Counts changes of the search, so only the last one is answered.
    asked: u64,
    /// Where a drag would land.
    mark: Option<Mark>,
    /// The last action that didn't work.
    problem: Option<Failure>,
    projects: projects::State,
}

/// What to show in place of a list of projects that was never read, because an
/// empty one says nothing then.
pub fn projects_unread(app: &App, k: &Kit) -> Option<El> {
    let loads = &app.features.sidebar.loads;
    if loads.projects_ready {
        return None;
    }
    let Some(failure) = &loads.projects_failure else {
        return Some(ui::loading(k, "Loading projects"));
    };
    let again = ui::button(
        k,
        "projects-again",
        "Load projects again",
        ButtonVariant::Neutral,
        true,
        |app, _| {
            if let Some(heir) = app.section_key() {
                app.pass("projects-again", heir);
            }
            load::reload(app);
        },
    );
    Some(
        col()
            .w_full()
            .gap(8.0)
            .child(ui::failure(k, failure))
            .child(row().child(again)),
    )
}

impl State {
    pub fn settled(&mut self) {
        super::clear(&mut self.problem);
        self.projects
            .problem
            .take_if(|(_, failure)| failure.uncertain());
    }

    /// Whether the first list of conversations is on its way.
    pub fn reading(&self) -> bool {
        !self.loads.ready && self.loads.failure.is_none()
    }

    /// Drop everything loaded from a server. Typed words stay with what they
    /// were typed for.
    pub fn forget(&mut self) {
        let open = self.edit.as_ref().map(|edit| edit.subject.clone());
        let resume = open.or(self.resume.take());
        actions::park(self);
        let mut parked = std::mem::take(&mut self.parked);
        for (edit, words) in &mut parked {
            edit.forget();
            // A new field, because undo could bring back the server's name.
            *words = resumed(&words.text);
        }
        let mut projects = std::mem::take(&mut self.projects);
        projects.forget();
        *self = Self {
            search: resumed(&self.search.text),
            settling: projects.sent() || parked.iter().any(|(edit, _)| edit.sent.is_some()),
            parked,
            resume,
            projects,
            ..Self::default()
        };
    }

    /// Drop what was typed for the last server too.
    pub fn leave(&mut self) {
        *self = Self::default();
    }
}

/// A field holding these words, all selected so typing replaces them.
fn filled(words: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.text = words.to_owned();
    edit.focus = words.len();
    edit
}

/// A field with someone's own words again, and the caret after them.
fn resumed(words: &str) -> TextEdit {
    let mut edit = filled(words);
    edit.anchor = edit.focus;
    edit
}

/// Something may have changed. The three lists are read together, because
/// several features show them and any change can move a row.
pub fn refresh(app: &mut App, _hint: &Hint) {
    sent::settling(app);
    load::reload(app);
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    if app.route != Route::Settings(Section::Projects) {
        // A half-typed path is kept, a finished error isn't.
        app.features.sidebar.projects.left();
    }
    reveal(app);
}

/// Make sure the open conversation's group isn't closed over it.
fn reveal(app: &mut App) {
    let Some(id) = app.thread_id().map(str::to_owned) else {
        return;
    };
    let Some(device) = app.api.as_ref().map(|api| api.device_id().to_owned()) else {
        return;
    };
    let state = &app.features.sidebar;
    if !state.search.text.trim().is_empty() || state.rows.iter().any(|row| row.key() == id) {
        return;
    }
    let shared = &app.shared;
    let blocks = order::arrange(
        &shared.threads,
        &shared.projects,
        shared.sidebar.as_ref(),
        &device,
    );
    let group = blocks.into_iter().find(|block| {
        block
            .threads
            .iter()
            .any(|index| shared.threads[*index].thread_id == id)
    });
    if let Some(block) = group {
        flip(app, &block.group);
    }
}

/// Open a closed group, or close an open one.
fn flip(app: &mut App, group: &Group) {
    let flipped = &mut app.features.sidebar.flipped;
    if !flipped.remove(group) {
        flipped.insert(group.clone());
    }
    arrange(app);
}

/// Rebuild the drawn list from what's loaded.
fn arrange(app: &mut App) {
    let Some(api) = app.api.clone() else { return };
    let shared = &app.shared;
    let blocks = order::arrange(
        &shared.threads,
        &shared.projects,
        shared.sidebar.as_ref(),
        api.device_id(),
    );
    let state = &mut app.features.sidebar;
    let rows = order::rows(
        &blocks,
        &shared.threads,
        &shared.projects,
        api.device_id(),
        &state.flipped,
        &state.search.text,
    );
    state.rows = rows;
    state.version += 1;
}

/// The left column.
pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    column::view(app, k, cx, layer)
}

/// Settings › Projects.
pub fn section(app: &App, k: &Kit, _cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    projects::view(app, k)
}

/// Typed text that only this window holds.
pub fn unsaved(app: &App) -> Vec<String> {
    let state = &app.features.sidebar;
    let mut found = actions::unsaved(state);
    found.extend(state.projects.unsaved());
    let mut seen = HashSet::new();
    found.retain(|words| seen.insert(*words));
    found.into_iter().map(str::to_owned).collect()
}

/// Whether the lists are being read now.
#[cfg(test)]
pub fn busy(app: &App) -> bool {
    app.features.sidebar.loads.busy()
}
