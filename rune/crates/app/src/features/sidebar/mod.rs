//! The conversation list, sections, search and projects.

mod actions;
mod column;
mod load;
mod menu;
mod order;
mod projects;
#[cfg(test)]
mod tests;

use crate::{App, Hint, Route, Section};
use actions::{Edit, Mark};
use lil_rune_core::Failure;
use order::{Group, Row};
use rune::{Cx, El, TextEdit};
use rune_kit::Kit;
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
    /// Where a drag would land.
    mark: Option<Mark>,
    /// The last action that didn't work.
    problem: Option<Failure>,
    projects: projects::State,
}

impl State {
    /// Drop everything loaded from a server.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Something may have changed. The three lists are read together, because
/// several features show them and any change can move a row.
pub fn refresh(app: &mut App, _hint: &Hint) {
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
