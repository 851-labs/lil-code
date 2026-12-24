//! Everything a person can do to a conversation, a section or the grouping.
//! Each one sends a single command, then reads the lists again.

use super::{
    State, arrange, filled, load,
    order::{Group, Row, beside, step},
    sent::{Sent, unconfirmed},
};
use crate::{App, app::Confirm, ui::visible};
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
use std::{collections::HashSet, time::Duration};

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
    pub sent: Option<Sent>,
}

impl Edit {
    /// Drop what came from the server. An answer still on its way is dropped
    /// too, so nothing is being saved any more.
    pub fn forget(&mut self) {
        self.before.clear();
        self.saving = false;
        self.failure = None;
    }

    /// It was saved, but something else was typed since. Go on from the saved
    /// name, or the older one would look like no change.
    fn go_on(&mut self) {
        if let Some(sent) = self.sent.take() {
            self.before = sent.words;
        }
        self.saving = false;
        self.failure = None;
    }

    fn typed(&self, draft: &TextEdit) -> bool {
        let name = draft.text.trim();
        !name.is_empty() && name != self.before
    }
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
    // One that isn't confirmed has its own notice.
    let failed = result.err().filter(|failure| !failure.uncertain());
    app.features.sidebar.problem = failed;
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

fn update(app: &mut App, input: ThreadUpdate, label: String, done: String) {
    let project = thread(app, &input.thread_id).and_then(|t| t.project_id.clone());
    app.send(
        THREAD_UPDATE,
        input,
        project.as_deref(),
        label,
        |app, result| {
            // The row looks the same from its name.
            if result.is_ok() {
                app.say.push(done);
            }
            settle(app, result);
        },
    );
}

fn title(app: &App, id: &str) -> String {
    thread(app, id).map_or_else(
        || "conversation".into(),
        |t| format!("“{}”", visible(&t.title)),
    )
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
    let verb = if pinned { "Pinned" } else { "Unpinned" };
    let done = format!("{verb} {}", title(app, id));
    update(app, input, label, done);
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
        run: Box::new(move |app| {
            archived(app, &id, true);
        }),
    });
}

pub fn restore(app: &mut App, id: &str) {
    archived(app, id, false);
}

fn archived(app: &mut App, id: &str, archived: bool) {
    let verb = if archived { "Archive" } else { "Restore" };
    let name = title(app, id);
    let label = format!("{verb} {name}");
    let input = ThreadUpdate {
        archived: Some(archived),
        ..blank(id)
    };
    // The row goes to another part of the list, so go on beside it.
    app.focus = Some(neighbor(app, id));
    let project = thread(app, id).and_then(|t| t.project_id.clone());
    let done = if archived { "Archived" } else { "Restored" };
    app.send(
        THREAD_UPDATE,
        input,
        project.as_deref(),
        label,
        move |app, result| {
            if result.is_ok() {
                app.say.push(format!("{done} {name}"));
            }
            settle(app, result);
        },
    );
}

/// The conversation listed after this one, or before it.
fn neighbor(app: &App, id: &str) -> String {
    let rows = app.features.sidebar.rows.iter();
    let ids: Vec<_> = rows
        .filter_map(|row| match row {
            Row::Thread { id, .. } => Some(id),
            Row::Heading { .. } => None,
        })
        .collect();
    let at = ids.iter().position(|other| *other == id);
    let near = at.and_then(|at| ids.get(at + 1).or_else(|| ids.get(at.checked_sub(1)?)));
    near.map_or_else(|| "sidebar-new".into(), |id| (*id).clone())
}

pub fn place(app: &mut App, id: &str, placement: Placement) {
    let label = format!("Move {}", title(app, id));
    // The server takes a placement only by itself.
    let input = ThreadUpdate {
        placement: Some(placement),
        ..blank(id)
    };
    let done = format!("Moved {}", title(app, id));
    update(app, input, label, done);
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
        .map_or_else(|| "section".into(), |s| format!("“{}”", visible(&s.name)))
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
    app.send(
        SIDEBAR_GROUP,
        input,
        None,
        "Change grouping",
        move |app, result| {
            if result.is_ok() {
                let words = match group_by {
                    Grouping::Project => "Grouped by project",
                    Grouping::Host => "Grouped by computer",
                    _ => "Not grouped",
                };
                app.say.push(words.into());
            }
            settle(app, result);
        },
    );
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
    let done = format!("Moved section {}", section_name(app, id));
    app.send(SECTION_MOVE, input, None, label, |app, result| {
        if result.is_ok() {
            app.say.push(done);
        }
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
            app.focus = Some("sidebar-new".into());
            let label = format!("Delete section {name}");
            let done = format!("Deleted section {name}");
            app.send(SECTION_DELETE, input, None, label, |app, result| {
                if result.is_ok() {
                    app.say.push(done);
                }
                settle(app, result);
            });
        }),
    });
}

// Names, edited in place

/// Open an editor, with the words left in it earlier if there are any.
pub fn edit(app: &mut App, subject: Subject, tx: &mut Tx) {
    let open = app.features.sidebar.edit.as_ref();
    if open.is_some_and(|edit| edit.subject == subject) || start(app, subject) {
        tx.focus_when_shown(EDITOR, false);
    }
}

fn start(app: &mut App, subject: Subject) -> bool {
    let Some(before) = current(app, &subject) else {
        return false;
    };
    let state = &mut app.features.sidebar;
    park(state);
    let kept = state.parked.iter().position(|(e, _)| e.subject == subject);
    let (edit, draft) = match kept.map(|at| state.parked.remove(at)) {
        Some((edit, draft)) => (Edit { before, ..edit }, draft),
        None => {
            let draft = filled(&before);
            let edit = Edit {
                subject,
                before,
                saving: false,
                failure: None,
                sent: None,
            };
            (edit, draft)
        }
    };
    state.draft = draft;
    state.edit = Some(edit);
    true
}

/// What the subject is called now, or `None` when it isn't here.
fn current(app: &App, subject: &Subject) -> Option<String> {
    match subject {
        Subject::Thread(id) => thread(app, id).map(|t| t.title.clone()),
        Subject::Section(id) => sections(app)
            .iter()
            .find(|s| s.section_id == *id)
            .map(|s| s.name.clone()),
        Subject::NewSection(_) => Some(String::new()),
    }
}

/// Close the open editor and keep its words, if it has any of its own.
pub fn park(state: &mut State) {
    let draft = std::mem::take(&mut state.draft);
    if let Some(edit) = state.edit.take()
        && (edit.typed(&draft) || edit.saving)
    {
        state.parked.push((edit, draft));
    }
}

/// Names only this window holds.
pub fn unsaved(state: &State) -> Vec<&'static str> {
    let open = state.edit.iter().map(|edit| (edit, &state.draft));
    let parked = state.parked.iter().map(|(edit, draft)| (edit, draft));
    open.chain(parked)
        .filter(|(edit, draft)| edit.typed(draft))
        .map(|(edit, _)| match edit.subject {
            Subject::Thread(_) => "a conversation name",
            Subject::Section(_) => "a section name",
            Subject::NewSection(_) => "a new section name",
        })
        .collect()
}

// Lost replies

/// Whether a lost reply was settled and the lists haven't been read since.
pub fn settled(app: &App) -> bool {
    let state = &app.features.sidebar;
    let parked = state.parked.iter().map(|(edit, _)| edit);
    let mut edits = state.edit.iter().chain(parked);
    edits.any(|edit| answered(app, edit).is_some())
}

/// The request to look for in the lists. The recovery card has had its say.
fn answered<'a>(app: &App, edit: &'a Edit) -> Option<&'a Sent> {
    let sent = edit.sent.as_ref().filter(|_| !edit.saving);
    sent.filter(|sent| !sent.open(app))
}

fn happened(app: &App, edit: &Edit, sent: &Sent) -> bool {
    match &edit.subject {
        Subject::NewSection(_) => sections(app)
            .iter()
            .any(|s| s.name == sent.words && !sent.before.contains(&s.section_id)),
        subject => current(app, subject).as_ref() == Some(&sent.words),
    }
}

/// Close editors whose name was saved after all, and put away an editor that
/// has no row to be on.
pub fn check(app: &mut App) {
    let state = &mut app.features.sidebar;
    let open = state
        .edit
        .take()
        .map(|e| (e, std::mem::take(&mut state.draft)));
    let was_open = open.is_some();
    let mut edits = std::mem::take(&mut state.parked);
    edits.extend(open);
    let mut kept = vec![];
    let mut last = false;
    let count = edits.len();
    for (at, (mut edit, draft)) in edits.into_iter().enumerate() {
        if let Some(sent) = answered(app, &edit) {
            let (done, same) = (happened(app, &edit, sent), draft.text.trim() == sent.words);
            if done && let Subject::NewSection(Some(_)) = edit.subject {
                app.notify("The section was created. The conversation isn’t in it yet.");
            }
            if done && same {
                continue;
            }
            edit.sent = None;
            edit.failure = None;
        }
        last = at + 1 == count;
        kept.push((edit, draft));
    }
    let open = (was_open && last).then(|| kept.pop()).flatten();
    app.features.sidebar.parked = kept;
    if let Some((edit, draft)) = open {
        app.features.sidebar.edit = Some(edit);
        app.features.sidebar.draft = draft;
    }

    let resume = app.features.sidebar.resume.take();
    let state = &app.features.sidebar;
    if let Some(subject) = resume
        && state.edit.is_none()
        && state.parked.iter().any(|(edit, _)| edit.subject == subject)
    {
        start(app, subject);
    }
    let edit = app.features.sidebar.edit.as_ref();
    if edit.is_some_and(|edit| !has_place(app, &edit.subject)) {
        park(&mut app.features.sidebar);
    }
}

/// Whether the editor for this can be seen.
fn has_place(app: &App, subject: &Subject) -> bool {
    let key = match subject {
        Subject::Thread(id) => id.clone(),
        Subject::Section(id) => Group::Section(id.clone()).key(),
        Subject::NewSection(_) => return can_create(app),
    };
    let mut rows = app.features.sidebar.rows.iter().map(Row::key);
    rows.any(|row| row == key)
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
        // From a conversation's menu, or the list's own.
        Subject::NewSection(Some(id)) => tx.focus_when_shown(id, true),
        Subject::NewSection(None) => tx.focus_when_shown("sidebar-organize", true),
    }
}

/// Focus left the editor. Save a finished name, drop an untouched one, and
/// leave anything with a problem open with its words.
pub fn left(app: &mut App) {
    let state = &app.features.sidebar;
    let Some(edit) = &state.edit else { return };
    // Losing the connection also takes the focus. That isn't a decision.
    if edit.saving || edit.failure.is_some() || !state.loads.ready {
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

/// Whether a new section must wait for an earlier one to be settled.
pub fn blocked(app: &App) -> bool {
    unconfirmed(app, SECTION_CREATE.name())
}

pub fn save(app: &mut App) {
    let blocked = blocked(app);
    let taken: Vec<_> = sections(app)
        .iter()
        .map(|s| (s.section_id.clone(), s.name.clone()))
        .collect();
    let state = &mut app.features.sidebar;
    let Some(edit) = &mut state.edit else { return };
    if edit.saving || (blocked && matches!(edit.subject, Subject::NewSection(_))) {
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
    let id = fresh_id();
    edit.saving = true;
    edit.failure = None;
    edit.sent = Some(Sent {
        id: id.clone(),
        words: name.clone(),
        before: taken
            .into_iter()
            .filter(|(_, taken)| *taken == name)
            .map(|(id, _)| id)
            .collect(),
    });
    match edit.subject.clone() {
        Subject::Thread(thread_id) => {
            let project = thread(app, &thread_id).and_then(|t| t.project_id.clone());
            let label = format!("Rename {}", title(app, &thread_id));
            let input = ThreadUpdate {
                request_id: id.clone(),
                title: Some(name),
                ..blank(&thread_id)
            };
            let project = project.as_deref();
            app.send(THREAD_UPDATE, input, project, label, move |app, result| {
                saved(app, &id, result);
            });
        }
        Subject::Section(section_id) => {
            let label = format!("Rename section {}", section_name(app, &section_id));
            let input = RenameSection {
                request_id: id.clone(),
                section_id,
                name,
            };
            app.send(SECTION_RENAME, input, None, label, move |app, result| {
                saved(app, &id, result);
            });
        }
        Subject::NewSection(member) => {
            let label = format!("Create section “{name}”");
            let made = format!("Created section “{name}”");
            let input = CreateSection {
                request_id: id.clone(),
                name,
            };
            app.send(SECTION_CREATE, input, None, label, move |app, result| {
                if let Ok(section) = &result {
                    app.say.push(made);
                    let section_id = section.section_id.clone();
                    let row = Group::Section(section_id.clone()).key();
                    app.follow = Some((row, &["new-section"]));
                    if let Some(member) = member {
                        let placement = Placement::Section {
                            section_id,
                            before_thread_id: None,
                        };
                        place(app, &member, placement);
                    }
                }
                saved(app, &id, result);
            });
        }
    }
}

/// Another editor may have opened since, so find the one that sent this.
fn saved<T>(app: &mut App, id: &str, result: Result<T, Failure>) {
    let state = &mut app.features.sidebar;
    let sent = |edit: &Edit| edit.sent.as_ref().is_some_and(|sent| sent.id == id);
    let open = state.edit.as_ref().is_some_and(sent);
    let parked = state.parked.iter().position(|(edit, _)| sent(edit));
    match result {
        Ok(_) if open => {
            let words = state.draft.text.trim().to_owned();
            let typed = |edit: &Edit| edit.sent.as_ref().is_some_and(|sent| sent.words != words);
            // What was typed since is a newer name, so go on with that.
            if let Some(edit) = state.edit.as_mut().filter(|edit| typed(edit))
                && !matches!(edit.subject, Subject::NewSection(_))
            {
                edit.go_on();
                return load::reload(app);
            }
            let edit = state.edit.take();
            state.draft = TextEdit::default();
            if edit.is_some_and(|edit| typed(&edit)) {
                let mut said = "The section was created before you finished its name.".to_owned();
                if !words.is_empty() {
                    said += &format!(" Rename it to “{}” if you like.", visible(&words));
                }
                app.notify(said);
            }
        }
        Ok(_) => {
            if let Some(at) = parked {
                let (edit, draft) = &mut state.parked[at];
                edit.go_on();
                if matches!(edit.subject, Subject::NewSection(_)) || !edit.typed(draft) {
                    state.parked.remove(at);
                }
            }
        }
        Err(failure) => {
            if !open && !failure.uncertain() {
                state.problem = Some(failure.clone());
            }
            let edit = match parked {
                Some(at) => state.parked.get_mut(at).map(|(edit, _)| edit),
                None => state.edit.as_mut().filter(|_| open),
            };
            if let Some(edit) = edit {
                edit.saving = false;
                if !failure.uncertain() {
                    edit.sent = None;
                }
                edit.failure = Some(failure);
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
    let state = &mut app.features.sidebar;
    state.mark = None;
    state.asked += 1;
    let (asked, words) = (state.asked, state.search.text.trim().to_owned());
    arrange(app);
    if words.is_empty() {
        return;
    }
    // Say what it found once they stop typing. Finding nothing is said there.
    let pause = async { tokio::time::sleep(Duration::from_millis(600)).await };
    app.link.run(pause, move |app, ()| {
        let state = &app.features.sidebar;
        if state.asked != asked || state.search.text.trim() != words {
            return;
        }
        let found: HashSet<_> = state
            .rows
            .iter()
            .filter_map(|row| match row {
                Row::Thread { id, .. } => Some(id),
                Row::Heading { .. } => None,
            })
            .collect();
        match found.len() {
            0 => {}
            1 => app.say.push("Found 1 conversation".into()),
            count => app.say.push(format!("Found {count} conversations")),
        }
    });
}

pub fn clear_search(app: &mut App) {
    app.features.sidebar.search = TextEdit::default();
    searched(app);
}
