//! Settings › Projects: which folders this computer knows, and which of them
//! it trusts.

use super::{
    filled, load, resumed,
    sent::{Sent, unconfirmed},
};
use crate::ui::Says as _;
use crate::{
    App,
    app::Confirm,
    ui::{self, visible},
};
use lil_rune_core::{
    Failure, fresh_id,
    protocol::{
        Bind, ProjectUpdate, ProjectView, Register,
        methods::{PROJECT_BIND, PROJECT_REGISTER, PROJECT_UPDATE},
    },
};
use rune::{El, FileDialogOptions, Key, KeyEvent, TextEdit, Tx, col, row, text};
use rune_kit::{
    Badge, BadgeVariant, ButtonVariant, Callout, Kit, RadioGroup, RadioItem, SelectOption,
    TextInput,
};
use std::path::Path;

/// The longest project name the server takes, in bytes.
const NAME: usize = 200;

/// The folder form is open, for a new project or an existing one.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Editing {
    Add,
    Move(String),
}

/// A folder and what goes with it. Kept until it's saved or canceled.
#[derive(Default)]
pub struct Form {
    path: TextEdit,
    name: TextEdit,
    /// Never chosen for the person.
    trusted: Option<bool>,
    saving: bool,
    pub(super) failure: Option<Failure>,
    sent: Option<Sent>,
}

impl Form {
    fn typed(&self) -> bool {
        !self.path.text.trim().is_empty() || !self.name.text.trim().is_empty()
    }

    /// Drop what came from the server. An answer still on its way is dropped
    /// too, so nothing is being saved any more.
    fn forget(&mut self) {
        self.path = resumed(&self.path.text);
        self.name = resumed(&self.name.text);
        self.saving = false;
        self.failure = None;
    }
}

/// A new name for a project.
#[derive(Default)]
struct Naming {
    words: TextEdit,
    before: String,
    saving: bool,
    failure: Option<Failure>,
    sent: Option<Sent>,
}

impl Naming {
    fn typed(&self) -> bool {
        let name = self.words.text.trim();
        !name.is_empty() && name != self.before
    }

    fn forget(&mut self) {
        self.words = resumed(&self.words.text);
        self.before.clear();
        self.saving = false;
        self.failure = None;
    }
}

#[derive(Default)]
pub struct State {
    editing: Option<Editing>,
    pub(super) form: Form,
    /// Forms put away while another one is open.
    forms: Vec<(Editing, Form)>,

    renaming: Option<String>,
    naming: Naming,
    /// Names put away while another project is renamed, by project.
    names: Vec<(String, Naming)>,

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

    /// Drop everything loaded from a server. Typed words stay with the
    /// project they were typed for.
    pub fn forget(&mut self) {
        if !self.form.typed() {
            self.close();
        }
        if !self.naming.typed() {
            self.close_rename();
        }
        self.form.forget();
        self.forms.iter_mut().for_each(|(_, form)| form.forget());
        self.naming.forget();
        self.names.iter_mut().for_each(|(_, name)| name.forget());
        self.changing = None;
        self.problem = None;
    }

    /// What only this window holds.
    pub fn unsaved(&self) -> Vec<&'static str> {
        let mut forms = std::iter::once(&self.form).chain(self.forms.iter().map(|(_, f)| f));
        let mut names = std::iter::once(&self.naming).chain(self.names.iter().map(|(_, n)| n));
        let folder = forms.any(Form::typed).then_some("a project folder");
        let name = names.any(Naming::typed).then_some("a project name");
        folder.into_iter().chain(name).collect()
    }

    fn all_sent(&self) -> impl Iterator<Item = &Sent> {
        let forms = std::iter::once(&self.form).chain(self.forms.iter().map(|(_, f)| f));
        let names = std::iter::once(&self.naming).chain(self.names.iter().map(|(_, n)| n));
        forms
            .filter(|form| !form.saving)
            .filter_map(|form| form.sent.as_ref())
            .chain(
                names
                    .filter(|name| !name.saving)
                    .filter_map(|name| name.sent.as_ref()),
            )
    }

    /// Whether anything still waits to learn what a request did.
    pub fn sent(&self) -> bool {
        self.all_sent().next().is_some()
    }

    /// Whether a lost reply was settled and the lists haven't been read since.
    pub fn settled(&self, app: &App) -> bool {
        self.all_sent().any(|sent| !sent.open(app))
    }

    fn close(&mut self) {
        self.editing = None;
        self.form = Form::default();
    }

    fn close_rename(&mut self) {
        self.renaming = None;
        self.naming = Naming::default();
    }
}

fn state(app: &mut App) -> &mut State {
    &mut app.features.sidebar.projects
}

/// Close what took effect after all, and free the rest to be sent again.
pub fn check(app: &mut App) {
    let mut state = std::mem::take(state(app));
    if let Some(editing) = state.editing.take()
        && let Some(form) = check_form(app, &editing, std::mem::take(&mut state.form))
    {
        state.editing = Some(editing);
        state.form = form;
    }
    let forms = std::mem::take(&mut state.forms).into_iter();
    state.forms = forms
        .filter_map(|(at, form)| check_form(app, &at, form).map(|form| (at, form)))
        .collect();
    if let Some(id) = state.renaming.take()
        && let Some(naming) = check_name(app, &id, std::mem::take(&mut state.naming))
    {
        state.renaming = Some(id);
        state.naming = naming;
    }
    let names = std::mem::take(&mut state.names).into_iter();
    state.names = names
        .filter_map(|(id, name)| check_name(app, &id, name).map(|name| (id, name)))
        .collect();
    *self::state(app) = state;
}

/// The form again, unless what it sent is done.
fn check_form(app: &App, editing: &Editing, mut form: Form) -> Option<Form> {
    let Some(sent) = form.sent.take_if(|sent| !form.saving && !sent.open(app)) else {
        return Some(form);
    };
    // The server resolves links, so the start of the path may differ.
    let last = |path: &str| Path::new(path).file_name().map(ToOwned::to_owned);
    let here = |project: &ProjectView| {
        let path = project.path.as_deref();
        path.is_some_and(|path| path == sent.words || last(path) == last(&sent.words))
            && Some(project.trusted) == form.trusted
    };
    let done = match editing {
        Editing::Add => app
            .shared
            .projects
            .iter()
            .any(|project| here(project) && !sent.before.contains(&project.project_id)),
        Editing::Move(id) => app.project(id).is_some_and(here),
    };
    form.failure = None;
    (!done || form.path.text.trim() != sent.words).then_some(form)
}

fn check_name(app: &App, id: &str, mut naming: Naming) -> Option<Naming> {
    let Some(sent) = naming
        .sent
        .take_if(|sent| !naming.saving && !sent.open(app))
    else {
        return Some(naming);
    };
    let done = app.project(id).is_some_and(|p| p.name == sent.words);
    naming.failure = None;
    (!done || naming.words.text.trim() != sent.words).then_some(naming)
}

// Actions

/// Open a form, with what was left in it earlier if there's anything. The
/// trust choice belongs to the folder, so another project asks again.
fn open(app: &mut App, editing: Editing, tx: &mut Tx) {
    let state = state(app);
    if state.editing.as_ref() != Some(&editing) {
        let form = std::mem::take(&mut state.form);
        if let Some(before) = state.editing.take()
            && form.typed()
        {
            state.forms.push((before, form));
        }
        if let Some(at) = state.forms.iter().position(|(at, _)| *at == editing) {
            state.form = state.forms.remove(at).1;
        }
        state.editing = Some(editing);
    }
    ui::land(tx, "project-path", false);
}

fn open_rename(app: &mut App, id: &str, name: &str, tx: &mut Tx) {
    let state = state(app);
    if state.renaming.as_deref() != Some(id) {
        let naming = std::mem::take(&mut state.naming);
        if let Some(before) = state.renaming.take()
            && naming.typed()
        {
            state.names.push((before, naming));
        }
        state.naming = match state.names.iter().position(|(at, _)| at == id) {
            Some(at) => state.names.remove(at).1,
            None => Naming {
                words: filled(name),
                ..Naming::default()
            },
        };
        state.naming.before = name.to_owned();
        state.renaming = Some(id.to_owned());
    }
    ui::land(tx, "project-name", false);
}

fn choose(app: &mut App, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose a project folder".into(),
        ..FileDialogOptions::default()
    };
    let editing = state(app).editing.clone();
    tx.open_folder(options, move |app: &mut App, picked, _| {
        let state = state(app);
        // Another form may be open by now.
        if state.editing != editing {
            return;
        }
        let form = &mut state.form;
        match picked {
            Ok(Some(path)) => match path.to_str() {
                Some(path) => {
                    // Trust was given to the folder named before.
                    if form.path.text != path {
                        form.trusted = None;
                    }
                    form.path = filled(path);
                    form.failure = None;
                }
                None => {
                    form.failure = Some(Failure::Invalid(
                        "That folder’s path has characters that can’t be sent. Choose another folder."
                            .into(),
                    ));
                }
            },
            Ok(None) => {}
            Err(_) => {
                form.failure = Some(Failure::Invalid(
                    "The folder picker didn’t open. Type the folder’s path instead.".into(),
                ));
            }
        }
    });
}

/// Whether adding must wait for an earlier request to be settled.
fn blocked(app: &App) -> bool {
    unconfirmed(app, PROJECT_REGISTER.name())
}

fn submit(app: &mut App) {
    let blocked = blocked(app);
    let projects = app.shared.projects.iter();
    let before = projects.map(|p| p.project_id.clone()).collect();
    let state = state(app);
    let Some(editing) = state.editing.clone() else {
        return;
    };
    let form = &mut state.form;
    let (Some(trusted), false) = (form.trusted, form.saving) else {
        return;
    };
    if blocked && editing == Editing::Add {
        return;
    }
    let path = form.path.text.trim().to_owned();
    if !Path::new(&path).is_absolute() {
        form.failure = Some(Failure::Invalid(
            "Enter the folder’s full path, starting with “/”.".into(),
        ));
        return;
    }
    let name = form.name.text.trim().to_owned();
    if name.len() > NAME {
        form.failure = Some(Failure::Invalid("That name is too long.".into()));
        return;
    }
    let id = fresh_id();
    form.saving = true;
    form.failure = None;
    form.sent = Some(Sent {
        id: id.clone(),
        words: path.clone(),
        before,
    });
    match editing {
        Editing::Add => {
            let label = format!("Add project {}", visible(&path));
            let input = Register {
                request_id: id,
                path,
                name: (!name.is_empty()).then_some(name),
                trusted,
            };
            app.send(PROJECT_REGISTER, input, None, label, |app, result| {
                finished(app, result, "Project added");
            });
        }
        Editing::Move(project_id) => {
            let label = format!(
                "Change folder of {} to {}",
                title(app, &project_id),
                visible(&path)
            );
            let input = Bind {
                request_id: id,
                project_id,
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
            let opener = opener(state(app));
            state(app).close();
            app.follow = Some((opener, &["project-form"]));
            app.notify(done);
        }
        Err(failure) => {
            let form = &mut state(app).form;
            form.saving = false;
            if !failure.uncertain() {
                form.sent = None;
            }
            form.failure = Some(failure);
        }
    }
    load::reload(app);
}

fn title(app: &App, id: &str) -> String {
    app.project(id)
        .map_or_else(|| "project".into(), |p| format!("“{}”", visible(&p.name)))
}

fn save_name(app: &mut App) {
    let state = state(app);
    let (Some(id), false) = (state.renaming.clone(), state.naming.saving) else {
        return;
    };
    let name = state.naming.words.text.trim().to_owned();
    let problem = if name.is_empty() {
        Some("Enter a name.")
    } else if name.len() > NAME {
        Some("That name is too long.")
    } else {
        None
    };
    if let Some(problem) = problem {
        state.naming.failure = Some(Failure::Invalid(problem.into()));
        return;
    }
    // Right after a save the list can still have the name before it.
    let same = state.naming.before.trim() == name;
    if same && app.project(&id).is_some_and(|p| p.name == name) {
        renamed(app);
        return;
    }
    let label = format!("Rename project {}", title(app, &id));
    let request_id = fresh_id();
    let naming = &mut self::state(app).naming;
    naming.saving = true;
    naming.failure = None;
    naming.sent = Some(Sent {
        id: request_id.clone(),
        words: name.clone(),
        before: vec![],
    });
    let input = ProjectUpdate {
        request_id,
        project_id: id,
        name,
    };
    app.send(PROJECT_UPDATE, input, None, label, |app, result| {
        match result {
            Ok(_) => {
                let naming = &mut self::state(app).naming;
                let words = naming.words.text.trim();
                // What was typed since is a newer name, so go on with that.
                if naming.sent.as_ref().is_some_and(|sent| sent.words != words) {
                    // The older name would look like no change.
                    if let Some(sent) = naming.sent.take() {
                        naming.before = sent.words;
                    }
                    (naming.saving, naming.failure) = (false, None);
                } else {
                    renamed(app);
                }
            }
            Err(failure) => {
                let naming = &mut self::state(app).naming;
                naming.saving = false;
                if !failure.uncertain() {
                    naming.sent = None;
                }
                naming.failure = Some(failure);
            }
        }
        load::reload(app);
    });
}

/// Trust is part of the folder's binding, so it's sent with the same path.
/// A name in a question can't add lines of its own.
fn one_line(words: &str) -> String {
    visible(words).replace(['\n', '\t'], "⏎")
}

fn set_trust(app: &mut App, project: &ProjectView, trusted: bool) {
    let Some(path) = project.path.clone() else {
        return;
    };
    let (id, name) = (project.project_id.clone(), one_line(&project.name));
    let (title, body, action) = if trusted {
        (
            format!("Trust “{name}”?"),
            format!(
                "Conversations you give access to, tasks, terminals and pull requests will work in {}. Trust it only if you know what’s in it.",
                one_line(&path)
            ),
            "Trust folder",
        )
    } else {
        (
            format!("Stop trusting “{name}”?"),
            format!(
                "Terminals open in {} close, and access tokens for this project stop working. No files are deleted.",
                one_line(&path)
            ),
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
            !state.form.saving,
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
    if can_add && state.editing == Some(Editing::Add) {
        page = page.child(form(app, k, None));
    }

    let loads = &shown.loads;
    let known = |failure: &&Failure| loads.projects_ready && app.bannered(failure);
    let failure = loads.projects_failure.as_ref();
    if let Some(failure) = failure.filter(|failure| !known(failure)) {
        page = page.child(ui::failure(k, failure)).child(ui::button(
            k,
            "projects-retry",
            "Try again",
            ButtonVariant::Neutral,
            true,
            |app, _| {
                app.pass("projects-retry", "settings-tab-Projects");
                load::reload(app);
            },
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
    if app.shared.projects.is_empty() && state.editing != Some(Editing::Add) {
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
    let can_rename = app.allows(PROJECT_UPDATE, None);
    let renaming = can_rename && state.renaming.as_deref() == Some(id);
    let name = visible(&project.name);
    let mut card = ui::card(k)
        .key(format!("project-{id}"))
        .role("listitem")
        .label(name.clone());

    if renaming {
        card = card.child(rename(app, k));
        if let Some(failure) = &state.naming.failure {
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
                    text(name.clone())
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
        Some(path) => text(visible(path))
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
        card = card.child(trouble(k, failure));
    }
    if can_bind && state.editing == Some(Editing::Move(id.to_owned())) {
        return card.child(form(app, k, Some(project)));
    }

    let mut actions = row().w_full().gap(8.0).flex_wrap();
    let called = called(app, project);
    let named = |button: El, action: &str| button.label(format!("{action} {called}"));
    let mut any = false;
    if can_rename && !renaming {
        let (id, name) = (id.to_owned(), project.name.clone());
        any = true;
        actions = actions.child(named(
            ui::button(
                k,
                &format!("project-rename-{id}"),
                "Rename",
                ButtonVariant::Neutral,
                !state.naming.saving,
                move |app, tx| open_rename(app, &id, &name, tx),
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
                !state.form.saving,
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
    if any {
        card.child(actions.key("actions"))
    } else {
        card
    }
}

/// Why a folder or its trust didn't change, and what to do.
fn trouble(k: &Kit, failure: &Failure) -> El {
    let (title, words) = match failure.code() {
        Some("busy") => (
            "The project is in use",
            "A conversation in it is still working. Let it finish or stop it, then try again.",
        ),
        Some("already_registered") => (
            "This folder is already a project",
            "Find it in the list to change its name, folder or trust.",
        ),
        _ => return ui::failure(k, failure),
    };
    Callout::danger()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
        .key("failure")
}

/// A project to choose in a menu. Copies of a repository often share a name, so
/// those say which folder they're in.
pub fn choice(app: &App, project: &ProjectView) -> SelectOption {
    let name = one_line(&project.name);
    let path = project.path.as_deref();
    let twins: Vec<_> = (app.shared.projects.iter())
        .filter(|other| other.project_id != project.project_id && one_line(&other.name) == name)
        .map(|other| other.path.as_deref().unwrap_or_default())
        .collect();
    let label = match path {
        _ if twins.is_empty() => name,
        Some(path) => format!("{name} · {}", one_line(tail(path, &twins))),
        None => format!("{name} · no folder here"),
    };
    let detail = match path.map(one_line) {
        Some(path) if project.trusted => path,
        Some(path) => format!("{path} · Not trusted"),
        None => "No folder on this device".into(),
    };
    SelectOption::new(&project.project_id, label).detail(detail)
}

/// The shortest end of a path that none of the others has.
fn tail<'a>(path: &'a str, others: &[&str]) -> &'a str {
    let ends = path.rmatch_indices('/').map(|(at, _)| at);
    ends.map(|at| &path[at..])
        .find(|end| !others.iter().any(|other| other.ends_with(end)))
        .map_or(path, |end| &end[1..])
}

/// What to call a project where only its name is heard. Folders often share one.
fn called(app: &App, project: &ProjectView) -> String {
    let name = visible(&project.name);
    let twins = app.shared.projects.iter();
    if twins.filter(|other| visible(&other.name) == name).count() < 2 {
        return name;
    }
    match &project.path {
        Some(path) => format!("{name}, {}", one_line(path)),
        None => format!("{name}, no folder here"),
    }
}

fn rename(app: &App, k: &Kit) -> El {
    let state = &app.features.sidebar.projects;
    let field = TextInput::new(&state.naming.words)
        .label("Project name")
        .width(None)
        .on_edit(|app: &mut App| &mut app.features.sidebar.projects.naming.words)
        .on_submit(|app: &mut App, _: &mut Tx| save_name(app))
        .on_key(|app: &mut App, key: &KeyEvent, _: &mut Tx| {
            let close = key.key == Key::Escape;
            // Its reply still needs it, so this waits as Cancel does.
            if close && !self::state(app).naming.saving {
                renamed(app);
            }
            close
        })
        .build(k)
        .key("project-name");
    row()
        .key("project-renaming")
        .w_full()
        .gap(8.0)
        .center_y()
        .child(field.grow(1.0).shrink().min_w(0.0))
        .child(ui::button(
            k,
            "project-name-save",
            if state.naming.saving {
                "Saving…"
            } else {
                "Save name"
            },
            ButtonVariant::Contrast,
            !state.naming.saving,
            |app, _| save_name(app),
        ))
        .child(ui::button(
            k,
            "project-name-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            !state.naming.saving,
            |app, _| renamed(app),
        ))
}

/// Close the name field and go back to the button that opened it.
fn renamed(app: &mut App) {
    let state = state(app);
    let opener = state.renaming.as_ref();
    let opener = opener.map(|id| format!("project-rename-{id}"));
    state.close_rename();
    if let Some(opener) = opener {
        app.follow = Some((opener, &["project-renaming"]));
    }
}

/// The button that opened the form.
fn opener(state: &State) -> String {
    match &state.editing {
        Some(Editing::Move(id)) => format!("project-move-{id}"),
        _ => "project-add".into(),
    }
}

fn cancel(app: &mut App) {
    let state = state(app);
    let opener = opener(state);
    state.close();
    app.focus = Some(opener);
}

/// Escape closes the form, once its reply no longer needs it.
fn closes(app: &mut App, key: &KeyEvent, _: &mut Tx) -> bool {
    let close = key.key == Key::Escape;
    if close && !state(app).form.saving {
        cancel(app);
    }
    close
}

/// Folders the server keeps closed, as `checkout::root` lists them.
const PRIVATE: [&str; 14] = [
    ".git",
    ".svn",
    ".hg",
    ".ssh",
    ".gnupg",
    ".aws",
    ".kube",
    ".codex",
    ".claude",
    ".opencode",
    ".gemini",
    ".antigravity",
    ".lil-code",
    "keychains",
];

/// Whether the server takes this folder as a project and then refuses all use
/// of it. Only this computer's home folder is known here.
fn closed(app: &App, path: &str) -> bool {
    let path = std::path::Path::new(path.trim());
    let private = |part: &std::ffi::OsStr| {
        let part = part.to_string_lossy().to_ascii_lowercase();
        PRIVATE.contains(&part.as_str())
    };
    let local = app.api.as_ref().is_some_and(|api| api.profile().is_some());
    let home = || std::env::home_dir().is_some_and(|home| home.starts_with(path));
    path.is_absolute() && (path.iter().any(private) || local && home())
}

/// Pick a folder and decide about trust, for a new project or a move.
fn form(app: &App, k: &Kit, project: Option<&ProjectView>) -> El {
    let state = &app.features.sidebar.projects.form;
    let path = TextInput::new(&state.path)
        .label("Folder path")
        .placeholder("/path/to/folder")
        .width(None)
        .on_edit(|app: &mut App| &mut app.features.sidebar.projects.form.path)
        .on_submit(|app: &mut App, _: &mut Tx| submit(app))
        .on_key(closes)
        .build(k)
        .key("project-path");
    let path = ui::explained(path, state.failure.as_ref());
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
                    "Tasks, terminals, pull requests and the conversations you choose can use its files.",
                )
                .on_select(|app: &mut App| self::state(app).form.trusted = Some(true)),
        )
        .item(
            RadioItem::new("Don’t trust it yet", state.trusted == Some(false))
                .key("trust-no")
                .description(
                    "The project is listed, but nothing opens, changes or runs files in it. You can trust it later.",
                )
                .on_select(|app: &mut App| self::state(app).form.trusted = Some(false)),
        )
        .build(k);

    let blocked = project.is_none() && blocked(app);
    let decided = !state.path.text.trim().is_empty() && state.trusted.is_some();
    let ready = decided && !state.saving && !blocked;
    let mut form = match project {
        None => ui::card(k)
            .key("project-form")
            .child(ui::heading(k, "Add a project", "")),
        Some(_) => col().key("project-form").w_full().gap(12.0).pt(4.0),
    };
    form = form.child(ui::field(k, "Folder", folder));
    // The field shows the path as it is, which can read as another one.
    let shown = visible(&state.path.text);
    if shown != state.path.text {
        form = form.child(
            text(format!("This path has hidden characters: {shown}"))
                .font(k.ty.small)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere()
                .role("status"),
        );
    }
    if closed(app, &state.path.text) {
        form = form.child(
            text("The server doesn’t open home folders, or folders inside private ones like .claude or .ssh. Files, terminals and agents won’t work in this one.")
                .font(k.ty.small)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere()
                .key("project-closed")
                .role("status"),
        );
    }
    if project.is_none() {
        let name = TextInput::new(&state.name)
            .label("Name")
            .placeholder("Uses the folder’s name if empty")
            .width(None)
            .on_edit(|app: &mut App| &mut app.features.sidebar.projects.form.name)
            .on_submit(|app: &mut App, _: &mut Tx| submit(app))
            .on_key(closes)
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
        form = form.child(trouble(k, failure));
    }
    if blocked {
        form = form.child(ui::note(
            k,
            "An earlier request may already have added a project. Look for it below and settle the notice at the top before adding another.",
        ));
    }
    let label = match (project, state.saving) {
        (None, false) => "Add project",
        (None, true) => "Adding…",
        (Some(_), false) => "Use this folder",
        (Some(_), true) => "Changing…",
    };
    let mut actions = row()
        .key("project-submit-row")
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
            |app, _| cancel(app),
        ));
    // Say why the button is off.
    if !decided && !state.saving {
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
                .min_w(0.0)
                .wrap_anywhere(),
        );
    }
    form.child(actions.key("actions"))
}
