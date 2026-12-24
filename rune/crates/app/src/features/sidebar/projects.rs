//! Settings › Projects: which folders this computer knows, and which of them
//! it trusts.

use super::load;
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, fresh_id,
    protocol::{
        Bind, ProjectUpdate, ProjectView, Register,
        methods::{PROJECT_BIND, PROJECT_REGISTER, PROJECT_UPDATE},
    },
};
use rune::{El, FileDialogOptions, Key, KeyEvent, TextEdit, Tx, col, row, text};
use rune_kit::{Badge, BadgeVariant, ButtonVariant, Kit, RadioGroup, RadioItem, TextInput};
use std::path::Path;

/// The longest project name the server takes, in bytes.
const NAME: usize = 200;

/// The folder form is open, for a new project or an existing one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Editing {
    Add,
    Move(String),
}

#[derive(Default)]
pub struct State {
    editing: Option<Editing>,
    path: TextEdit,
    name: TextEdit,
    /// Never chosen for the person.
    trusted: Option<bool>,
    saving: bool,
    pub(super) failure: Option<Failure>,

    renaming: Option<String>,
    rename: TextEdit,
    rename_saving: bool,
    rename_failure: Option<Failure>,

    /// The project whose trust is changing.
    changing: Option<String>,
    /// What went wrong with a project's trust.
    pub(super) problem: Option<(String, Failure)>,
}

impl State {
    /// Another page opened. Unsent words stay.
    pub fn left(&mut self) {
        self.problem = None;
    }

    fn close(&mut self) {
        self.editing = None;
        self.path = TextEdit::default();
        self.name = TextEdit::default();
        self.trusted = None;
        self.saving = false;
        self.failure = None;
    }

    fn close_rename(&mut self) {
        self.renaming = None;
        self.rename = TextEdit::default();
        self.rename_saving = false;
        self.rename_failure = None;
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.sidebar.projects
}

fn filled(words: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.text = words.to_owned();
    edit.focus = words.len();
    edit
}

// Actions

fn open(app: &mut App, editing: Editing, tx: &mut Tx) {
    // The trust choice belongs to the folder, so a new folder asks again.
    state(app).close();
    state(app).editing = Some(editing);
    tx.focus_when_shown("project-path", false);
}

fn choose(_: &mut App, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose a project folder".into(),
        ..FileDialogOptions::default()
    };
    tx.open_folder(options, |app: &mut App, picked, _| {
        let state = state(app);
        match picked {
            Ok(Some(path)) => match path.to_str() {
                Some(path) => {
                    state.path = filled(path);
                    state.failure = None;
                }
                None => {
                    state.failure = Some(Failure::Invalid(
                        "That folder’s path has characters that can’t be sent. Choose another folder."
                            .into(),
                    ));
                }
            },
            Ok(None) => {}
            Err(_) => {
                state.failure = Some(Failure::Invalid(
                    "The folder picker didn’t open. Type the folder’s path instead.".into(),
                ));
            }
        }
    });
}

fn submit(app: &mut App) {
    let state = state(app);
    let (Some(editing), Some(trusted), false) =
        (state.editing.clone(), state.trusted, state.saving)
    else {
        return;
    };
    let path = state.path.text.trim().to_owned();
    if !Path::new(&path).is_absolute() {
        state.failure = Some(Failure::Invalid(
            "Enter the folder’s full path, starting with “/”.".into(),
        ));
        return;
    }
    let name = state.name.text.trim().to_owned();
    if name.len() > NAME {
        state.failure = Some(Failure::Invalid("That name is too long.".into()));
        return;
    }
    state.saving = true;
    state.failure = None;
    match editing {
        Editing::Add => {
            let label = format!("Add project {path}");
            let input = Register {
                request_id: fresh_id(),
                path,
                name: (!name.is_empty()).then_some(name),
                trusted,
            };
            app.send(PROJECT_REGISTER, input, None, label, |app, result| {
                finished(app, result, "Project added");
            });
        }
        Editing::Move(id) => {
            let label = format!("Change folder of {}", title(app, &id));
            let input = Bind {
                request_id: fresh_id(),
                project_id: id,
                path,
                trusted,
            };
            app.send(PROJECT_BIND, input, None, label, |app, result| {
                finished(app, result, "Folder changed");
            });
        }
    }
}

fn finished<T>(app: &mut App, result: Result<T, Failure>, done: &str) {
    match result {
        Ok(_) => {
            state(app).close();
            app.notify(done);
        }
        Err(failure) => {
            state(app).saving = false;
            state(app).failure = Some(failure);
        }
    }
    load::reload(app);
}

fn title(app: &App, id: &str) -> String {
    app.project(id)
        .map_or_else(|| "project".into(), |p| format!("“{}”", p.name))
}

fn save_name(app: &mut App) {
    let state = state(app);
    let (Some(id), false) = (state.renaming.clone(), state.rename_saving) else {
        return;
    };
    let name = state.rename.text.trim().to_owned();
    let problem = if name.is_empty() {
        Some("Enter a name.")
    } else if name.len() > NAME {
        Some("That name is too long.")
    } else {
        None
    };
    if let Some(problem) = problem {
        state.rename_failure = Some(Failure::Invalid(problem.into()));
        return;
    }
    if app.project(&id).is_some_and(|p| p.name == name) {
        self::state(app).close_rename();
        return;
    }
    let label = format!("Rename project {}", title(app, &id));
    self::state(app).rename_saving = true;
    self::state(app).rename_failure = None;
    let input = ProjectUpdate {
        request_id: fresh_id(),
        project_id: id,
        name,
    };
    app.send(PROJECT_UPDATE, input, None, label, |app, result| {
        match result {
            Ok(_) => self::state(app).close_rename(),
            Err(failure) => {
                let state = self::state(app);
                state.rename_saving = false;
                state.rename_failure = Some(failure);
            }
        }
        load::reload(app);
    });
}

/// Trust is part of the folder's binding, so it's sent with the same path.
fn set_trust(app: &mut App, project: &ProjectView, trusted: bool) {
    let Some(path) = project.path.clone() else {
        return;
    };
    let (id, name) = (project.project_id.clone(), project.name.clone());
    let (title, body, action) = if trusted {
        (
            format!("Trust “{name}”?"),
            format!(
                "Conversations you give access to, tasks, terminals and pull requests will work in {path}. Trust it only if you know what’s in it."
            ),
            "Trust folder",
        )
    } else {
        (
            format!("Stop trusting “{name}”?"),
            "Its open terminals close, and access tokens for this project stop working. No files are deleted."
                .into(),
            "Stop trusting",
        )
    };
    app.ask(Confirm {
        title,
        body,
        action: action.into(),
        danger: !trusted,
        run: Box::new(move |app| {
            state(app).changing = Some(id.clone());
            state(app).problem = None;
            let label = if trusted {
                format!("Trust project “{name}”")
            } else {
                format!("Stop trusting project “{name}”")
            };
            let input = Bind {
                request_id: fresh_id(),
                project_id: id.clone(),
                path,
                trusted,
            };
            app.send(PROJECT_BIND, input, None, label, move |app, result| {
                let state = state(app);
                state.changing = None;
                state.problem = result.err().map(|failure| (id, failure));
                load::reload(app);
            });
        }),
    });
}

// The page

pub fn view(app: &App, k: &Kit) -> El {
    let shown = &app.features.sidebar;
    let state = &shown.projects;
    let can_add = app.allows(PROJECT_REGISTER, None);
    let mut head = row().w_full().gap(16.0).items_start().child(
        ui::heading(
            k,
            "Projects",
            "A project is a folder on this computer. Conversations can belong to one.",
        )
        .grow(1.0)
        .shrink()
        .min_w(0.0),
    );
    if can_add && state.editing != Some(Editing::Add) {
        head = head.child(ui::button(
            k,
            "project-add",
            "Add project",
            ButtonVariant::Neutral,
            true,
            |app, tx| open(app, Editing::Add, tx),
        ));
    }
    let mut page = col().key("projects").w_full().gap(16.0).child(head);
    if !can_add && !app.allows(PROJECT_BIND, None) {
        page = page.child(ui::note(
            k,
            "This connection can see projects but can’t add or change them.",
        ));
    }
    if state.editing == Some(Editing::Add) {
        page = page.child(form(app, k, None));
    }

    let loads = &shown.loads;
    if let Some(failure) = &loads.projects_failure {
        page = page.child(ui::failure(k, failure)).child(ui::button(
            k,
            "projects-retry",
            "Try again",
            ButtonVariant::Neutral,
            true,
            |app, _| load::reload(app),
        ));
    }
    if !loads.projects_ready {
        if loads.projects_failure.is_none() {
            page = page.child(ui::loading(k, "Loading projects"));
        }
        return page;
    }
    if loads.unreadable_projects > 0 {
        page = page.child(ui::note(
            k,
            &format!(
                "{} can’t be shown by this build.",
                match loads.unreadable_projects {
                    1 => "1 project".into(),
                    n => format!("{n} projects"),
                }
            ),
        ));
    }
    if app.shared.projects.is_empty() && state.editing.is_none() {
        let next = if can_add {
            "Add a folder to work on its files with Lil Code."
        } else {
            "Projects appear here when they’re added."
        };
        page = page.child(ui::card(k).child(ui::empty(k, "No projects yet", next)));
    }
    let mut list = col()
        .key("project-list")
        .role("list")
        .label("Projects")
        .w_full()
        .gap(12.0);
    for project in &app.shared.projects {
        list = list.child(card(app, k, project));
    }
    page.child(list)
}

fn card(app: &App, k: &Kit, project: &ProjectView) -> El {
    let id = project.project_id.as_str();
    let state = &app.features.sidebar.projects;
    let can_bind = app.allows(PROJECT_BIND, None);
    let mut card = ui::card(k)
        .key(format!("project-{id}"))
        .role("listitem")
        .label(project.name.clone());

    if state.renaming.as_deref() == Some(id) {
        card = card.child(rename(app, k));
        if let Some(failure) = &state.rename_failure {
            card = card.child(ui::failure(k, failure));
        }
    } else {
        let trust = match (&project.path, project.trusted) {
            (None, _) => Badge::new("No folder here").variant(BadgeVariant::Neutral),
            (Some(_), true) => Badge::new("Trusted").variant(BadgeVariant::Success),
            (Some(_), false) => Badge::new("Not trusted").variant(BadgeVariant::Warning),
        };
        card = card.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(project.name.clone())
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .truncate()
                        .shrink()
                        .min_w(0.0),
                )
                .child(trust.build(k)),
        );
    }
    card = card.child(match &project.path {
        // Wrapped, not cut: the end of a path is the part that matters.
        Some(path) => text(path.clone())
            .font(k.ty.mono)
            .color(k.c.text_muted)
            .w_full()
            .wrap_anywhere(),
        None => ui::note(
            k,
            "This project came from another computer. Choose its folder here to work on its files.",
        ),
    });
    if project.path.is_some() && !project.trusted {
        card = card.child(ui::note(
            k,
            "Files, tasks, terminals and pull requests are off until you trust this folder.",
        ));
    }
    if let Some((_, failure)) = state.problem.as_ref().filter(|(at, _)| at == id) {
        card = card
            .child(ui::failure(k, failure))
            .children(busy(k, failure));
    }
    if state.editing == Some(Editing::Move(id.to_owned())) {
        return card.child(form(app, k, Some(project)));
    }

    let mut actions = row().w_full().gap(8.0).wrap();
    let named = |button: El, action: &str| button.label(format!("{action} {}", project.name));
    let mut any = false;
    if app.allows(PROJECT_UPDATE, None) && state.renaming.as_deref() != Some(id) {
        let (id, name) = (id.to_owned(), project.name.clone());
        any = true;
        actions = actions.child(named(
            ui::button(
                k,
                &format!("project-rename-{id}"),
                "Rename",
                ButtonVariant::Neutral,
                !state.rename_saving,
                move |app, tx| {
                    let state = self::state(app);
                    state.close_rename();
                    state.renaming = Some(id.clone());
                    state.rename = filled(&name);
                    tx.focus_when_shown("project-name", false);
                },
            ),
            "Rename",
        ));
    }
    if can_bind {
        any = true;
        let to = Editing::Move(id.to_owned());
        let label = if project.path.is_some() {
            "Change folder"
        } else {
            "Choose folder"
        };
        actions = actions.child(named(
            ui::button(
                k,
                &format!("project-move-{id}"),
                label,
                ButtonVariant::Neutral,
                !state.saving,
                move |app, tx| open(app, to.clone(), tx),
            ),
            label,
        ));
        if project.path.is_some() {
            let busy = state.changing.as_deref() == Some(id);
            let (label, project_) = (
                if project.trusted {
                    "Stop trusting"
                } else {
                    "Trust"
                },
                project.clone(),
            );
            actions = actions.child(named(
                ui::button(
                    k,
                    &format!("project-trust-{id}"),
                    label,
                    ButtonVariant::Neutral,
                    !busy,
                    move |app, _| set_trust(app, &project_, !project_.trusted),
                ),
                label,
            ));
        }
    }
    if any { card.child(actions) } else { card }
}

/// The server refuses while work may be using the folder. Say what to do.
fn busy(k: &Kit, failure: &Failure) -> Option<El> {
    failure.is("busy").then(|| {
        ui::note(
            k,
            "A conversation in this project is still working. Let it finish or stop it, then try again.",
        )
    })
}

fn rename(app: &App, k: &Kit) -> El {
    let state = &app.features.sidebar.projects;
    let field = TextInput::new(&state.rename)
        .label("Project name")
        .width(None)
        .on_edit(|app: &mut App| &mut app.features.sidebar.projects.rename)
        .on_submit(|app: &mut App, _: &mut Tx| save_name(app))
        .on_key(|app: &mut App, key: &KeyEvent, _: &mut Tx| {
            let close = key.key == Key::Escape;
            if close {
                self::state(app).close_rename();
            }
            close
        })
        .build(k)
        .key("project-name");
    row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(field.grow(1.0).shrink().min_w(0.0))
        .child(ui::button(
            k,
            "project-name-save",
            if state.rename_saving {
                "Saving…"
            } else {
                "Save name"
            },
            ButtonVariant::Contrast,
            !state.rename_saving,
            |app, _| save_name(app),
        ))
        .child(ui::button(
            k,
            "project-name-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            !state.rename_saving,
            |app, _| self::state(app).close_rename(),
        ))
}

/// Pick a folder and decide about trust, for a new project or a move.
fn form(app: &App, k: &Kit, project: Option<&ProjectView>) -> El {
    let state = &app.features.sidebar.projects;
    let path = TextInput::new(&state.path)
        .label("Folder path")
        .placeholder("/path/to/folder")
        .width(None)
        .on_edit(|app: &mut App| &mut app.features.sidebar.projects.path)
        .on_submit(|app: &mut App, _: &mut Tx| submit(app))
        .build(k)
        .key("project-path");
    let folder = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(path.grow(1.0).shrink().min_w(0.0))
        .child(ui::button(
            k,
            "project-choose",
            "Choose folder…",
            ButtonVariant::Neutral,
            !state.saving,
            choose,
        ));
    let trust = RadioGroup::new()
        .key("project-trust")
        .label("Do you trust this folder?")
        .hide_label()
        .item(
            RadioItem::new("Trust this folder", state.trusted == Some(true))
                .key("trust-yes")
                .description(
                    "Tasks, terminals, pull requests and conversations you give access to can use its files. You still choose access for each message.",
                )
                .on_select(|app: &mut App| self::state(app).trusted = Some(true)),
        )
        .item(
            RadioItem::new("Don’t trust it yet", state.trusted == Some(false))
                .key("trust-no")
                .description(
                    "The project is listed, but nothing opens, changes or runs files in it. You can trust it later.",
                )
                .on_select(|app: &mut App| self::state(app).trusted = Some(false)),
        )
        .build(k);

    let ready = !state.path.text.trim().is_empty() && state.trusted.is_some() && !state.saving;
    let mut form = match project {
        None => ui::card(k)
            .key("project-form")
            .child(ui::heading(k, "Add a project", "")),
        Some(_) => col().key("project-form").w_full().gap(12.0).pt(4.0),
    };
    form = form.child(ui::field(k, "Folder", folder));
    if project.is_none() {
        let name = TextInput::new(&state.name)
            .label("Name")
            .placeholder("Uses the folder’s name if empty")
            .width(None)
            .on_edit(|app: &mut App| &mut app.features.sidebar.projects.name)
            .on_submit(|app: &mut App, _: &mut Tx| submit(app))
            .build(k)
            .key("project-new-name");
        form = form.child(ui::field(k, "Name", name));
    }
    form = form.child(ui::field(k, "Do you trust this folder?", trust));
    if project.is_some_and(|p| p.path.is_some()) {
        form = form.child(ui::note(
            k,
            "Changing the folder closes the project’s open terminals and stops its access tokens. No files move.",
        ));
    }
    if let Some(failure) = &state.failure {
        form = form
            .child(ui::failure(k, failure))
            .children(busy(k, failure));
    }
    let label = match (project, state.saving) {
        (None, false) => "Add project",
        (None, true) => "Adding…",
        (Some(_), false) => "Use this folder",
        (Some(_), true) => "Changing…",
    };
    let mut actions = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(ui::button(
            k,
            "project-submit",
            label,
            ButtonVariant::Contrast,
            ready,
            |app, _| submit(app),
        ))
        .child(ui::button(
            k,
            "project-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            !state.saving,
            |app, _| self::state(app).close(),
        ));
    // Say why the button is off.
    if !ready && !state.saving {
        let missing = if state.path.text.trim().is_empty() {
            "Choose a folder first."
        } else {
            "Decide whether you trust it first."
        };
        actions = actions.child(
            text(missing)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .shrink()
                .min_w(0.0),
        );
    }
    form.child(actions)
}
