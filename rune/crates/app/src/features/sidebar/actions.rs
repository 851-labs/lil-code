//! Everything a person can do to a conversation, a section or the grouping.
//! Each one sends a single command, then reads the lists again.

use super::{
    arrange, load,
    order::{Group, beside, step},
};
use crate::{App, app::Confirm};
use lil_code_protocol::valid_label;
use lil_rune_core::{
    Failure, fresh_id,
    model::{Activity, Open, Thread},
    protocol::{
        CreateSection, DeleteSection, GroupThreads, Grouping, MoveSection, Placement,
        RenameSection, Status, ThreadUpdate,
        methods::{
            SECTION_CREATE, SECTION_DELETE, SECTION_MOVE, SECTION_RENAME, SIDEBAR_GROUP,
            THREAD_UPDATE,
        },
    },
};
use rune::{TextEdit, Tx};

/// The longest names the server takes, in bytes.
const TITLE: usize = 200;
const SECTION: usize = 120;

/// The key of the one open name editor.
pub const EDITOR: &str = "sidebar-editor";

/// What the open name editor is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Thread(String),
    Section(String),
    /// A new section, and a conversation to put in it.
    NewSection(Option<String>),
}

pub struct Edit {
    pub subject: Subject,
    /// What the name was, to tell whether anything changed.
    before: String,
    pub saving: bool,
    pub failure: Option<Failure>,
}

/// What's being dragged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dragged {
    Thread(String),
    Section(String),
}

/// The row a drag is over, and which side of it the item would land on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub row: String,
    pub after: bool,
}

// What's allowed

/// Rename, pin and archive work for a filtered organizer too.
pub fn can_update(app: &App, thread: &Thread) -> bool {
    app.allows(THREAD_UPDATE, thread.project_id.as_deref())
}

/// Order and sections cover every conversation, so only an unfiltered
/// connection that can see them may change them.
pub fn can_place(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(THREAD_UPDATE, None)
}

pub fn can_group(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(SIDEBAR_GROUP, None)
}

pub fn can_create(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(SECTION_CREATE, None)
}

pub fn can_rename_section(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(SECTION_RENAME, None)
}

pub fn can_move_section(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(SECTION_MOVE, None)
}

pub fn can_delete(app: &App) -> bool {
    app.shared.sidebar.is_some() && app.allows(SECTION_DELETE, None)
}

pub fn thread<'a>(app: &'a App, id: &str) -> Option<&'a Thread> {
    app.shared.threads.iter().find(|t| t.thread_id == id)
}

// Conversations

/// Show the result, and read the lists either way: a refusal usually means
/// something moved.
fn settle<T>(app: &mut App, result: Result<T, Failure>) {
    app.features.sidebar.problem = result.err();
    load::reload(app);
}

fn blank(id: &str) -> ThreadUpdate {
    ThreadUpdate {
        request_id: fresh_id(),
        thread_id: id.into(),
        pinned: None,
        archived: None,
        title: None,
        placement: None,
    }
}

fn update(app: &mut App, input: ThreadUpdate, label: String) {
    let project = thread(app, &input.thread_id).and_then(|t| t.project_id.clone());
    app.send(THREAD_UPDATE, input, project.as_deref(), label, settle);
}

fn title(app: &App, id: &str) -> String {
    thread(app, id).map_or_else(|| "conversation".into(), |t| format!("“{}”", t.title))
}

pub fn pin(app: &mut App, id: &str, pinned: bool) {
    let label = format!(
        "{} {}",
        if pinned { "Pin" } else { "Unpin" },
        title(app, id)
    );
    let input = ThreadUpdate {
        pinned: Some(pinned),
        ..blank(id)
    };
    update(app, input, label);
}

/// Archiving doesn't stop work, so say that before hiding work that may still
/// be going.
pub fn archive(app: &mut App, id: &str) {
    let Some(item) = thread(app, id) else { return };
    let body = match (&item.status, item.status.activity()) {
        (_, Activity::Finished) => return archived(app, id, true),
        (Open::Known(Status::Waiting), _) => {
            "It’s waiting for you. It stays that way in Archived until you answer or stop it."
        }
        (_, Activity::Active) => "It’s still working. Archiving hides it but doesn’t stop it.",
        (_, Activity::Unknown) => {
            "This build doesn’t know its status, so it may still be working. Archiving hides it but doesn’t stop it."
        }
    };
    let id = id.to_owned();
    app.ask(Confirm {
        title: format!("Archive {}?", title(app, &id)),
        body: body.into(),
        action: "Archive".into(),
        danger: false,
        run: Box::new(move |app| archived(app, &id, true)),
    });
}

pub fn restore(app: &mut App, id: &str) {
    archived(app, id, false);
}

fn archived(app: &mut App, id: &str, archived: bool) {
    let verb = if archived { "Archive" } else { "Restore" };
    let label = format!("{verb} {}", title(app, id));
    let input = ThreadUpdate {
        archived: Some(archived),
        ..blank(id)
    };
    update(app, input, label);
}

pub fn place(app: &mut App, id: &str, placement: Placement) {
    let label = format!("Move {}", title(app, id));
    // The server takes a placement only by itself.
    let input = ThreadUpdate {
        placement: Some(placement),
        ..blank(id)
    };
    update(app, input, label);
}

/// The order a conversation can be moved within, if it has one.
fn siblings<'a>(app: &'a App, group: &Group) -> Option<&'a [String]> {
    let sidebar = app.shared.sidebar.as_ref()?;
    match group {
        Group::Pinned => Some(&sidebar.pinned_thread_ids),
        Group::Section(id) => sidebar
            .sections
            .iter()
            .find(|s| s.section_id == *id)
            .map(|s| s.thread_ids.as_slice()),
        _ => None,
    }
}

fn within(group: &Group, before: Option<String>) -> Option<Placement> {
    match group {
        Group::Pinned => Some(Placement::Pinned {
            before_thread_id: before,
        }),
        Group::Section(id) => Some(Placement::Section {
            section_id: id.clone(),
            before_thread_id: before,
        }),
        _ => None,
    }
}

/// Where one step up or down leads, or `None` at the end.
pub fn nudged(app: &App, id: &str, group: &Group, up: bool) -> Option<Placement> {
    within(group, step(siblings(app, group)?, id, up)?)
}

// Sections and grouping

pub fn sections(app: &App) -> &[lil_rune_core::protocol::Section] {
    app.shared.sidebar.as_ref().map_or(&[], |s| &s.sections)
}

fn section_name(app: &App, id: &str) -> String {
    sections(app)
        .iter()
        .find(|s| s.section_id == id)
        .map_or_else(|| "section".into(), |s| format!("“{}”", s.name))
}

fn section_order(app: &App) -> Vec<String> {
    let ids = sections(app).iter().map(|s| s.section_id.clone());
    ids.collect()
}

pub fn group_by(app: &mut App, group_by: Grouping) {
    let input = GroupThreads {
        request_id: fresh_id(),
        group_by,
    };
    app.send(SIDEBAR_GROUP, input, None, "Change grouping", settle);
}

/// The section to move before, one step up or down.
pub fn section_step(app: &App, id: &str, up: bool) -> Option<Option<String>> {
    step(&section_order(app), id, up)
}

pub fn move_section(app: &mut App, id: &str, before: Option<String>) {
    let label = format!("Move section {}", section_name(app, id));
    let input = MoveSection {
        request_id: fresh_id(),
        section_id: id.into(),
        before_section_id: before,
    };
    app.send(SECTION_MOVE, input, None, label, |app, result| {
        settle(app, result);
    });
}

pub fn delete_section(app: &mut App, id: &str) {
    let name = section_name(app, id);
    let input = DeleteSection {
        request_id: fresh_id(),
        section_id: id.into(),
    };
    app.ask(Confirm {
        title: format!("Delete section {name}?"),
        body: "Its conversations stay. They move back to the main list.".into(),
        action: "Delete section".into(),
        danger: true,
        run: Box::new(move |app| {
            let label = format!("Delete section {name}");
            app.send(SECTION_DELETE, input, None, label, |app, result| {
                settle(app, result);
            });
        }),
    });
}

// Names, edited in place

pub fn edit(app: &mut App, subject: Subject, tx: &mut Tx) {
    let before = match &subject {
        Subject::Thread(id) => thread(app, id).map(|t| t.title.clone()),
        Subject::Section(id) => sections(app)
            .iter()
            .find(|s| s.section_id == *id)
            .map(|s| s.name.clone()),
        Subject::NewSection(_) => Some(String::new()),
    };
    let Some(before) = before else { return };
    let state = &mut app.features.sidebar;
    // All of it selected, so typing replaces it.
    let mut draft = TextEdit::default();
    draft.text = before.clone();
    draft.focus = before.len();
    state.draft = draft;
    state.edit = Some(Edit {
        subject,
        before,
        saving: false,
        failure: None,
    });
    tx.focus_when_shown(EDITOR, false);
}

/// Close the editor and return to the row it was on.
pub fn cancel(app: &mut App, tx: &mut Tx) {
    let Some(edit) = app.features.sidebar.edit.take() else {
        return;
    };
    app.features.sidebar.draft = TextEdit::default();
    match edit.subject {
        Subject::Thread(id) => tx.focus_when_shown(id, true),
        Subject::Section(id) => tx.focus_when_shown(Group::Section(id).key(), true),
        Subject::NewSection(_) => {}
    }
}

/// Focus left the editor. Save a finished name, drop an untouched one, and
/// leave anything with a problem open with its words.
pub fn left(app: &mut App) {
    let state = &app.features.sidebar;
    let Some(edit) = &state.edit else { return };
    if edit.saving || edit.failure.is_some() {
        return;
    }
    let name = state.draft.text.trim();
    if name.is_empty() || name == edit.before {
        app.features.sidebar.edit = None;
        app.features.sidebar.draft = TextEdit::default();
    } else {
        save(app);
    }
}

pub fn save(app: &mut App) {
    let state = &mut app.features.sidebar;
    let Some(edit) = &mut state.edit else { return };
    if edit.saving {
        return;
    }
    let name = state.draft.text.trim().to_owned();
    if name == edit.before && !name.is_empty() {
        state.edit = None;
        return;
    }
    let longest = match edit.subject {
        Subject::Thread(_) => TITLE,
        _ => SECTION,
    };
    if !valid_label(&name, longest) {
        let problem = if name.is_empty() {
            "Enter a name."
        } else if name.len() > longest {
            "That name is too long."
        } else {
            "Use a name on one line, without hidden characters."
        };
        edit.failure = Some(Failure::Invalid(problem.into()));
        return;
    }
    edit.saving = true;
    edit.failure = None;
    match edit.subject.clone() {
        Subject::Thread(id) => {
            let project = thread(app, &id).and_then(|t| t.project_id.clone());
            let label = format!("Rename {}", title(app, &id));
            let input = ThreadUpdate {
                title: Some(name),
                ..blank(&id)
            };
            app.send(THREAD_UPDATE, input, project.as_deref(), label, saved);
        }
        Subject::Section(id) => {
            let label = format!("Rename section {}", section_name(app, &id));
            let input = RenameSection {
                request_id: fresh_id(),
                section_id: id,
                name,
            };
            app.send(SECTION_RENAME, input, None, label, |app, result| {
                saved(app, result);
            });
        }
        Subject::NewSection(member) => {
            let label = format!("Create section “{name}”");
            let input = CreateSection {
                request_id: fresh_id(),
                name,
            };
            app.send(SECTION_CREATE, input, None, label, move |app, result| {
                if let (Ok(made), Some(member)) = (&result, member) {
                    let placement = Placement::Section {
                        section_id: made.section_id.clone(),
                        before_thread_id: None,
                    };
                    place(app, &member, placement);
                }
                saved(app, result);
            });
        }
    }
}

fn saved<T>(app: &mut App, result: Result<T, Failure>) {
    let state = &mut app.features.sidebar;
    match result {
        Ok(_) => {
            state.edit = None;
            state.draft = TextEdit::default();
        }
        Err(failure) => {
            if let Some(edit) = &mut state.edit {
                edit.saving = false;
                edit.failure = Some(failure);
            } else {
                state.problem = Some(failure);
            }
        }
    }
    load::reload(app);
}

// Dragging

/// What dropping here would do. `None` when it can't land here or wouldn't
/// change anything.
pub enum Drop {
    Place(String, Placement),
    Section(String, Option<String>),
}

pub fn drop_on(
    app: &App,
    dragged: &Dragged,
    group: &Group,
    target: Option<&str>,
    after: bool,
) -> Option<Drop> {
    match (dragged, target) {
        (Dragged::Thread(id), _) => {
            let placed = |group: &Group| siblings(app, group).is_some_and(|ids| ids.contains(id));
            let placement = match (group, target) {
                (Group::Archived, _) => return None,
                (Group::Pinned | Group::Section(_), target) => {
                    let order = siblings(app, group)?;
                    // A heading means the top of its group.
                    let before = match target {
                        Some(target) if target == id => return None,
                        Some(target) => beside(order, id, target, after),
                        None => order.iter().find(|other| *other != id).cloned(),
                    };
                    let here = order.iter().position(|other| other == id);
                    if here.is_some_and(|at| order.get(at + 1) == before.as_ref()) {
                        return None;
                    }
                    within(group, before)?
                }
                // The rest has no order of its own. Landing there only takes
                // the conversation out of where it was.
                _ => {
                    let mut homes = sections(app)
                        .iter()
                        .map(|s| Group::Section(s.section_id.clone()));
                    if !placed(&Group::Pinned) && !homes.any(|home| placed(&home)) {
                        return None;
                    }
                    Placement::Default {}
                }
            };
            Some(Drop::Place(id.clone(), placement))
        }
        (Dragged::Section(id), None) => {
            let Group::Section(target) = group else {
                return None;
            };
            if target == id {
                return None;
            }
            let order = section_order(app);
            let before = beside(&order, id, target, after);
            let at = order.iter().position(|other| other == id)?;
            (order.get(at + 1) != before.as_ref()).then(|| Drop::Section(id.clone(), before))
        }
        (Dragged::Section(_), Some(_)) => None,
    }
}

pub fn dropped(app: &mut App, action: Drop) {
    match action {
        Drop::Place(id, placement) => place(app, &id, placement),
        Drop::Section(id, before) => move_section(app, &id, before),
    }
}

/// Search as the person types.
pub fn searched(app: &mut App) {
    app.features.sidebar.mark = None;
    arrange(app);
}

pub fn clear_search(app: &mut App) {
    app.features.sidebar.search = TextEdit::default();
    searched(app);
}
