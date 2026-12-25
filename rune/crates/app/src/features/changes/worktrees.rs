//! The project's managed worktrees. One can only be removed while the server
//! says it's clean and unused, and never by force.

use super::{access, words, writes};
use crate::ui::Says as _;
use crate::{App, app::Confirm, ui};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::Thread,
    protocol::{ManagedList, ManagedQuery, ManagedTree, RemoveTree, methods},
};
use rune::{El, Tx, col, row, text};
use rune_kit::{ButtonVariant, Callout, Kit, ScrollBar};

/// A removal whose outcome isn't known.
struct Lost {
    request: String,
    thread: String,
    state: String,
    found: Option<Found>,
}

#[derive(Clone, Copy)]
enum Found {
    Gone,
    Untouched,
    Unclear,
}

#[derive(Default)]
pub(super) struct Worktrees {
    gate: Gate,
    list: Option<Vec<ManagedTree>>,
    failure: Option<Failure>,
    /// Being checked or removed.
    busy: Option<String>,
    removing: bool,
    trouble: Option<Failure>,
    lost: Option<Lost>,
}

impl Worktrees {
    #[cfg(test)]
    pub fn idle(&self) -> bool {
        self.busy.is_none()
    }

    pub fn next(&self) -> Self {
        let mut next = Self {
            gate: self.gate.clone(),
            ..Self::default()
        };
        next.gate.reset();
        next
    }
}

fn state(app: &mut App) -> &mut Worktrees {
    &mut app.features.changes.worktrees
}

fn project(app: &App) -> Option<String> {
    super::place(app).map(|place| place.project)
}

pub(super) fn load(app: &mut App) {
    let Some(project_id) = project(app) else {
        return;
    };
    if !app.allows(methods::WORKTREE_LIST, Some(&project_id)) {
        return;
    }
    if access::ended(app, &project_id) {
        return;
    }
    settled_elsewhere(app, &project_id);
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    let query = ManagedQuery {
        project_id: project_id.clone(),
        thread_id: None,
    };
    access::read(
        app,
        methods::WORKTREE_LIST,
        query,
        &project_id,
        move |app, result: Result<ManagedList, _>| {
            let state = state(app);
            let Some(again) = state.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(list) => {
                    state.failure = None;
                    state.list = Some(list.worktrees);
                    compare(state);
                }
                Err(failure) => {
                    // A lost removal is judged only by a new list.
                    if !matches!(failure, Failure::Offline) || state.lost.is_some() {
                        state.list = None;
                    }
                    state.failure = Some(failure);
                }
            }
            if again {
                load(app);
            }
        },
    );
}

/// The recovery list in the main view can also settle a lost removal. One
/// still unconfirmed is taken up again, even after a restart.
fn settled_elsewhere(app: &mut App, project: &str) {
    if let Some(lost) = &app.features.changes.worktrees.lost {
        if writes::unconfirmed(app, &lost.request) {
            return;
        }
        state(app).lost = None;
    }
    let waiting = writes::removal(app, project).filter(|waiting| !waiting.sending);
    if let Some(write) = waiting.map(|waiting| waiting.write) {
        let text = |name| write.text(name).unwrap_or_default().to_owned();
        state(app).lost = Some(Lost {
            thread: text("threadId"),
            state: text("expectedState"),
            found: None,
            request: write.request,
        });
    }
}

fn compare(state: &mut Worktrees) {
    let (Some(lost), Some(list)) = (&mut state.lost, &state.list) else {
        return;
    };
    let now = list.iter().find(|tree| tree.thread_id == lost.thread);
    lost.found = Some(match now {
        None => Found::Gone,
        Some(tree) if tree.expected_state.as_ref() == Some(&lost.state) => Found::Untouched,
        Some(_) => Found::Unclear,
    });
}

fn title(app: &App, id: &str) -> String {
    let thread = app.shared.threads.iter().find(|t| t.thread_id == id);
    match thread.map(|thread| thread.title.trim()) {
        Some(title) if !title.is_empty() => words::brief(title, 80),
        _ => format!("Conversation {}", id.chars().take(8).collect::<String>()),
    }
}

/// The title, with part of the ID when another worktree has the same one.
fn distinct(app: &App, id: &str) -> String {
    let name = title(app, id);
    let list = app.features.changes.worktrees.list.iter().flatten();
    let twins = list.filter(|tree| title(app, &tree.thread_id) == name);
    if twins.count() > 1 {
        let start: String = id.chars().take(8).collect();
        format!("{name} ({start})")
    } else {
        name
    }
}

/// Look again right before asking, so the question is about what's there now.
fn check(app: &mut App, thread: String) {
    let Some(project_id) = project(app) else {
        return;
    };
    let waiting = access::ended(app, &project_id) || writes::removal(app, &project_id).is_some();
    let worktrees = state(app);
    if waiting || worktrees.busy.is_some() || worktrees.lost.is_some() {
        return;
    }
    worktrees.busy = Some(thread.clone());
    worktrees.trouble = None;
    let query = ManagedQuery {
        project_id: project_id.clone(),
        thread_id: Some(thread.clone()),
    };
    let project_scope = project_id.clone();
    access::read(
        app,
        methods::WORKTREE_LIST,
        query,
        &project_scope,
        move |app, result: Result<ManagedList, _>| {
            if project(app).as_ref() != Some(&project_id) || access::ended(app, &project_id) {
                return;
            }
            state(app).busy = None;
            let list = match result {
                Ok(list) => list,
                Err(failure) => {
                    state(app).trouble = Some(failure);
                    return;
                }
            };
            // A question may take over only the page that was pressed.
            let here = app.pane_visible(crate::Pane::Changes)
                && app.features.changes.view == super::View::Worktrees;
            if !here || app.confirm.is_some() {
                return load(app);
            }
            let tree = list.worktrees.into_iter().find(|t| t.thread_id == thread);
            match tree {
                Some(tree) if safe(&tree) => ask(app, project_id, tree),
                // The list shows why it can't be removed any more.
                _ => {
                    app.notify("This worktree can’t be removed now. Nothing was removed.");
                    app.follow = Some(("worktrees-refresh".into(), &["worktrees"]));
                    load(app);
                }
            }
        },
    );
}

fn safe(tree: &ManagedTree) -> bool {
    tree.state == "clean" && tree.expected_state.is_some()
}

fn ask(app: &mut App, project: String, tree: ManagedTree) {
    let mut names: Vec<String> = tree
        .affected_thread_ids
        .iter()
        .take(5)
        .map(|id| format!("• {}", distinct(app, id)))
        .collect();
    let more = tree.affected_thread_ids.len().saturating_sub(names.len());
    if more > 0 {
        names.push(format!("• and {more} more"));
    }
    let Some(state) = tree.expected_state else {
        return;
    };
    let thread = tree.thread_id;
    app.ask(Confirm {
        title: "Remove this worktree?".into(),
        body: format!(
            "Deletes its folder. These conversations keep their messages but can’t work with files any more:\n\n{}\n\nClose any editor using the folder first. This can’t be undone.",
            names.join("\n")
        ),
        action: "Remove worktree".into(),
        danger: true,
        run: Box::new(move |app| {
            app.focus = Some("worktrees-refresh".into());
            remove(app, project, thread, state);
        }),
    });
}

fn remove(app: &mut App, project_id: String, thread: String, expected: String) {
    if project(app).as_ref() != Some(&project_id) || state(app).busy.is_some() {
        return;
    }
    if writes::removal(app, &project_id).is_some() {
        return writes::refused(app);
    }
    let request_id = fresh_id();
    let name = title(app, &thread);
    state(app).busy = Some(thread.clone());
    state(app).removing = true;
    let input = RemoveTree {
        request_id: request_id.clone(),
        project_id: project_id.clone(),
        thread_id: thread.clone(),
        expected_state: expected.clone(),
    };
    let label = format!("Remove the worktree of “{name}”");
    let scope = project_id.clone();
    let what = label.clone();
    writes::send(
        app,
        methods::WORKTREE_REMOVE,
        input,
        &scope,
        label,
        move |app, result| {
            if result.is_ok() {
                app.notify("Worktree removed");
            }
            if project(app).as_ref() != Some(&project_id) || access::ended(app, &project_id) {
                if let Err(failure) = result {
                    writes::missed(app, &what, &failure);
                }
                return;
            }
            let state = state(app);
            state.busy = None;
            state.removing = false;
            match result {
                Ok(_) => {
                    if let Some(list) = &mut state.list {
                        list.retain(|tree| tree.thread_id != thread);
                    }
                }
                Err(failure) if failure.uncertain() => {
                    state.lost = Some(Lost {
                        request: request_id,
                        thread,
                        state: expected,
                        found: None,
                    });
                }
                Err(failure) => state.trouble = Some(failure),
            }
            load(app);
        },
    );
}

pub(super) fn view(app: &App, thread: Option<&Thread>, k: &Kit) -> El {
    let state = &app.features.changes.worktrees;
    let Some(project) = app.on_project() else {
        return ui::empty(
            k,
            "No project",
            "Worktrees belong to a project, and this conversation isn’t in one.",
        );
    };
    if !app.allows(methods::WORKTREE_LIST, Some(project)) {
        return ui::empty(
            k,
            "Not permitted",
            "This connection can’t use Git in this project. Connect with a token that allows it.",
        );
    }
    let mut page = col().w_full().px(12.0).pb(12.0).gap(10.0).child(
        row()
            .w_full()
            .gap(8.0)
            .items_center()
            .child(
                text("Separate checkouts made for conversations.")
                    .font(k.ty.small)
                    .color(k.c.text_muted)
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap_anywhere(),
            )
            .child(ui::button(
                k,
                "worktrees-refresh",
                "Refresh",
                ButtonVariant::Ghost,
                true,
                |app, _| {
                    self::state(app).trouble = None;
                    load(app);
                },
            )),
    );
    if let Some(lost) = &state.lost {
        page = page.child(checked(app, k, lost, state.gate.busy()).key("lost"));
    } else if let Some(failure) = &state.trouble {
        page = page.child(words::trouble(k, failure));
    }
    let waiting = writes::removal(app, project);
    if state.busy.is_none() && waiting.as_ref().is_some_and(|waiting| waiting.sending) {
        page = page.child(ui::note(k, "A worktree is being removed.").key("elsewhere"));
    }
    let known = |failure: &&Failure| state.list.is_some() && app.bannered(failure);
    if let Some(failure) = state.failure.as_ref().filter(|f| !known(f)) {
        page = page.child(words::trouble(k, failure).key("unread"));
    }
    page = match &state.list {
        None if state.failure.is_none() => page.child(ui::loading(k, "Checking worktrees")),
        None => page,
        Some(list) if list.is_empty() => page.child(ui::empty(
            k,
            "No worktrees",
            "Start a conversation in a new worktree to keep its edits apart from your own.",
        )),
        Some(list) => {
            let free = waiting.is_none() && state.busy.is_none() && state.lost.is_none();
            page.children(
                list.iter()
                    .map(|tree| card(app, state, thread, tree, free, k)),
            )
        }
    };
    page.key("worktrees")
        .scroll(rune::ScrollSpec::default())
        .scroll_margin(ui::ROOM)
        .scroll_bar(k)
}

fn card(
    app: &App,
    state: &Worktrees,
    open: Option<&Thread>,
    tree: &ManagedTree,
    free: bool,
    k: &Kit,
) -> El {
    let name = distinct(app, &tree.thread_id);
    let working = state.busy.as_ref() == Some(&tree.thread_id);
    let (words, detail) = match tree.state.as_str() {
        "clean" if tree.expected_state.is_some() => (
            "Clean".to_owned(),
            "No edits or new commits. It’s safe to remove.",
        ),
        "clean" => ("Clean".to_owned(), "The server won’t remove it right now."),
        "busy" => (
            "In use".to_owned(),
            "An agent or terminal is using it, or prompts are waiting in its queue.",
        ),
        "changed" => (
            "Has changes".to_owned(),
            "It has edits, new commits or other files, such as build output, so this app won’t remove it.",
        ),
        "unavailable" => (
            "Can’t be checked".to_owned(),
            "Its folder is missing, moved or can’t be read, or checking took too long. Refresh to try again.",
        ),
        other => (
            format!("Unknown ({})", words::name(other)),
            "This app doesn’t know this state, so it won’t offer to remove it.",
        ),
    };
    let base = words::sha(&tree.base_commit);
    let others = tree.affected_thread_ids.len().saturating_sub(1);
    let mut facts = format!("{words} · from {base}");
    if others > 0 {
        facts.push_str(&format!(
            " · shared with {}",
            words::count(others, "other conversation", "other conversations")
        ));
    }
    let known = app
        .shared
        .threads
        .iter()
        .any(|thread| thread.thread_id == tree.thread_id);
    let here = open.is_some_and(|open| tree.affected_thread_ids.contains(&open.thread_id));
    let mut actions = row().w_full().gap(6.0).items_center();
    if here {
        actions = actions.child(
            text("This conversation")
                .font(k.ty.small)
                .color(k.c.text_accent),
        );
    } else if known {
        let id = tree.thread_id.clone();
        actions = actions.child(
            rune_kit::Button::new("Open conversation")
                .variant(ButtonVariant::Ghost)
                .on_press(move |app: &mut App, _: &mut Tx| app.visit(id.clone()))
                .build(k)
                .label(format!("Open conversation {name}"))
                .key("open"),
        );
    }
    actions = actions.child(row().grow(1.0));
    if safe(tree) {
        let id = tree.thread_id.clone();
        let ready = free && app.allows(methods::WORKTREE_REMOVE, app.on_project());
        actions = actions.child(
            rune_kit::Button::new(match (working, state.removing) {
                (true, true) => "Removing…",
                (true, false) => "Checking…",
                _ => "Remove…",
            })
            .variant(ButtonVariant::Neutral)
            // On while it looks, so it keeps the keyboard focus.
            .disabled(!(ready || working && !state.removing))
            .on_press(move |app: &mut App, _: &mut Tx| check(app, id.clone()))
            .build(k)
            .label(format!("Remove the worktree of {name}"))
            .key("remove"),
        );
    }
    let mut card = ui::card(k)
        .key(format!("worktree-{}", tree.thread_id))
        .role("group")
        .label(format!("Worktree of {name}, {words}"))
        .padding(12.0)
        .gap(6.0)
        .child(
            text(name)
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere(),
        )
        .child(
            text(facts)
                .font(k.ty.small)
                .color(k.c.text_base)
                .w_full()
                .wrap_anywhere(),
        )
        .child(
            text(detail)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .w_full()
                .wrap_anywhere(),
        );
    if safe(tree) || here || known {
        card = card.child(actions.key("actions"));
    }
    card
}

fn checked(app: &App, k: &Kit, lost: &Lost, reading: bool) -> El {
    let name = title(app, &lost.thread);
    let (title, words) = match lost.found {
        _ if reading => (
            "Checking what happened",
            "The removal wasn’t confirmed.".to_owned(),
        ),
        Some(Found::Gone) => (
            "It isn’t listed any more",
            format!(
                "The server let go of the worktree of “{name}”. That usually means its folder was removed, but Git can fail halfway, so look for the folder before you settle this."
            ),
        ),
        Some(Found::Untouched) => (
            "Nothing was removed",
            format!("The worktree of “{name}” is exactly as it was, so you can try again."),
        ),
        Some(Found::Unclear) => (
            "It may be partly removed",
            format!(
                "The worktree of “{name}” is still listed but isn’t the same. Look at its folder before doing anything else."
            ),
        ),
        None => (
            "The removal wasn’t confirmed",
            "The worktrees couldn’t be read either. Refresh to check.".to_owned(),
        ),
    };
    let request = lost.request.clone();
    Callout::warning()
        .wrap_anywhere()
        .says(title, words)
        .child(row().key("worktree-checked-row").pt(6.0).child(ui::button(
            k,
            "worktree-checked",
            "I checked it",
            ButtonVariant::Neutral,
            !reading && lost.found.is_some(),
            move |app, _| {
                app.dismiss(&request);
                state(app).lost = None;
                app.focus = Some("worktrees-refresh".into());
                load(app);
            },
        )))
        .build(k)
        .role("alert")
}
