//! MCP connections and project extensions.
//!
//! Everything a program or a project file says is untrusted. It's drawn as
//! plain text and never decides what the app does. Reviewing and granting are
//! the owner's job, so those reads act as the owner. Running a tool uses the
//! project's own narrow token.

mod call;
mod extensions;
mod mcp;
mod schema;
#[cfg(test)]
mod tests;
mod text;

use crate::ui::{Marked as _, Says as _};
use crate::{App, Hint, Route, Section, features::sidebar, ui};
use lil_rune_core::{
    Failure,
    protocol::{ProjectView, methods::Method},
};
use rune::{Cx, El, col};
use rune_kit::{ButtonVariant, Callout, Kit, Select, SelectAppearance, SelectOption, SelectState};

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "mcp.discover",
    "mcp.register",
    "mcp.list",
    "mcp.call",
    "mcp.revoke",
    "extension.list",
    "extension.inspect",
    "extension.enable",
    "extension.revoke",
];

#[derive(Default)]
pub struct State {
    /// Grants belong to a project, so nothing loads until one is picked.
    project: Option<String>,
    picker: SelectState,
    pub(super) mcp: mcp::State,
    call: call::State,
    pub(super) extensions: extensions::State,
}

impl State {
    /// Drop everything loaded from a server. What was typed stays, and so does
    /// a run whose end isn't known.
    pub fn forget(&mut self) {
        self.mcp.forget();
        self.call.forget();
        self.extensions.reset();
        self.picker = SelectState::default();
    }

    /// Drop what was typed for the last server too.
    pub fn leave(&mut self) {
        *self = Self::default();
    }
}

/// The connection ends, and the reply to a running tool with it.
pub fn ending(app: &mut App) {
    if let Some(tool) = app.features.tools.call.running_tool() {
        let words = format!(
            "The connection ended while “{}” was running. It may still finish.",
            text::line(tool, 60)
        );
        app.notify(words);
    }
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    if visible(app) && hint.touches(app.features.tools.project.as_deref()) {
        load(app);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    if visible(app) {
        load(app);
    }
}

fn visible(app: &App) -> bool {
    app.route == Route::Settings(Section::Tools)
}

/// Reload the lists. Never runs a program.
fn load(app: &mut App) {
    mcp::load(app);
    extensions::load(app);
}

fn choose(app: &mut App, project: &str) {
    let state = &mut app.features.tools;
    if state.project.as_deref() == Some(project) {
        return;
    }
    state.project = Some(project.into());
    state.mcp.reset();
    state.extensions.reset();
    state.call.leave();
    load(app);
}

/// Why this connection can't use a method in the project, if it can't.
fn blocked<I, O>(app: &App, method: Method<I, O>, project: &str) -> Option<Failure> {
    let api = app.api.as_ref()?;
    api.permits(method, Some(project)).err()
}

/// What stopped a read or a change, in this feature's own terms.
fn problem(k: &Kit, failure: &Failure) -> El {
    let (title, words) = match failure.code() {
        Some("untrusted") => (
            "This project isn’t trusted",
            "Trust its folder on this device in Settings › Projects, then try again.",
        ),
        Some("busy") => (
            "Other tools are running",
            "Wait for one to finish, then try again. Nothing ran.",
        ),
        Some("already_registered") => (
            "That name is taken",
            "Revoke the old connection first, or choose another name.",
        ),
        _ => return ui::failure(k, failure),
    };
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
}

/// A list that didn't load. Reading changes nothing, so unlike a lost change
/// it's safe to ask again.
fn unread(k: &Kit, key: &str, what: &str, failure: &Failure) -> El {
    if !failure.uncertain() && *failure != Failure::Offline {
        return problem(k, failure).key(key.to_owned());
    }
    let from = format!("{key}-again");
    Callout::warning()
        .wrap_anywhere()
        .says(
            format!("Couldn’t load {what}"),
            "The server’s reply was lost. Anything shown here may be out of date.",
        )
        .action(ui::button(
            k,
            &format!("{key}-again"),
            "Load again",
            ButtonVariant::Neutral,
            true,
            move |app, _| {
                app.pass(&from, "settings-tab-Tools");
                load(app);
            },
        ))
        .build(k)
        .key(key.to_owned())
        .role("alert")
}

/// Settings › Tools.
pub fn section(app: &App, k: &Kit, _cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let page = col()
        .key("tools")
        .w_full()
        .gap(24.0)
        .child(ui::heading(
            k,
            "Tools",
            "Approve local MCP programs and shared skills for one project at a time. \
             Approvals stay on this device.",
        ))
        .child(picker(app, k, layer));
    if let Some(unread) = sidebar::projects_unread(app, k) {
        return page.child(unread);
    }
    let state = &app.features.tools;
    let Some(project) = state.project.as_deref().and_then(|id| app.project(id)) else {
        return page.child(ui::note(
            k,
            if app.shared.projects.is_empty() {
                "There are no projects here yet. Add one in Settings › Projects."
            } else {
                "Pick a project to see its tools."
            },
        ));
    };
    page.children(untrusted(k, project))
        .child(mcp::view(app, project, k, layer))
        .child(extensions::view(app, project, k))
}

fn picker(app: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let state = &app.features.tools;
    let options = app.shared.projects.iter().map(|project| {
        let detail = match (&project.path, project.trusted) {
            (None, _) => "No folder here",
            (_, false) => "Not trusted",
            _ => "",
        };
        SelectOption::new(project.project_id.clone(), text::line(&project.name, 60)).detail(detail)
    });
    let select = Select::options("tools-project", options)
        .marked(k)
        .label("Project")
        .placeholder("Choose a project")
        .appearance(SelectAppearance::Field)
        .fill()
        .disabled(app.shared.projects.is_empty())
        .current(state.project.as_deref())
        .open_state(&state.picker, |app: &mut App| {
            &mut app.features.tools.picker
        })
        .on_choose(|app: &mut App, id: &str, _| choose(app, id))
        .build(k, layer);
    ui::field(k, "Project", select)
}

fn untrusted(k: &Kit, project: &ProjectView) -> Option<El> {
    let (title, words) = if project.path.is_none() {
        (
            "This project has no folder on this device",
            "Choose its folder and trust it before using tools here.",
        )
    } else if !project.trusted {
        (
            "This project isn’t trusted",
            "Programs and extensions only work in a project you trust on this device. \
             You can still revoke what was approved before.",
        )
    } else {
        return None;
    };
    Some(
        Callout::warning()
            .wrap_anywhere()
            .says(title, words)
            .action(ui::button(
                k,
                "tools-open-projects",
                "Open Projects",
                ButtonVariant::Neutral,
                true,
                |app, _| app.open_settings(Section::Projects),
            ))
            .build(k)
            .key("tools-untrusted")
            .role("status"),
    )
}

/// A titled part of the page.
fn part(k: &Kit, key: &str, title: &str, detail: &str) -> El {
    col()
        .key(key.to_owned())
        .w_full()
        .gap(12.0)
        .role("group")
        .label(title.to_owned())
        .child(ui::heading(k, title, detail))
}

/// This connection can't see a list at all.
fn no_access(k: &Kit, failure: &Failure, scope: &str) -> El {
    let next = match failure {
        Failure::NotPermitted(_) => format!(
            "Connect as the owner, or with a token that has the “{scope}” permission for this project."
        ),
        _ => String::new(),
    };
    Callout::neutral()
        .wrap_anywhere()
        .says(
            "Not available with this connection",
            format!("{failure} {next}").trim().to_owned(),
        )
        .build(k)
        .role("status")
}
