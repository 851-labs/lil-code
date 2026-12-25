//! The Agents panel, 320 to 900 points wide.

use super::{
    agents::{self, Agents, Child},
    tasks_view::state,
    words,
};
use crate::{
    App,
    ui::{self, visible},
};
use lil_rune_core::{
    model::{Activity, Kept, Open, Thread},
    protocol::{
        Access, ListSubagents, Status,
        methods::{SUBAGENT_CANCEL, SUBAGENT_LIST},
    },
};
use rune::{Cx, El, TextEdit, Tx, col, row, text};
use rune_kit::{ButtonVariant, Kit, TextArea};

/// Lines of a result shown before “Show all”.
const PREVIEW: usize = 6;

pub fn pane(app: &App, k: &Kit, _cx: &mut Cx<App>) -> El {
    let Some(thread) = app.thread() else {
        return ui::empty(
            k,
            "No conversation open",
            "Work a conversation hands to other agents appears here.",
        );
    };
    let body = match agents::parent(thread) {
        Some(link) => delegated(app, link, k),
        None => overview(app, thread, k),
    };
    // Mounting follows the turn on screen, however the panel was opened.
    // Unmounting ends any wait.
    col()
        .key(format!("agents-{}-{}", thread.thread_id, thread.turn_id))
        .w_full()
        .h_full()
        .on_mount(|app: &mut App, _| agents::sync(app))
        .on_unmount(|app: &mut App, _| agents::sync(app))
        .child(
            col()
                .key("agents-scroll")
                .w_full()
                .child(
                    col()
                        .w_full()
                        .px(16.0)
                        .pt(6.0)
                        .pb(20.0)
                        .gap(16.0)
                        .child(body),
                )
                .scroll(rune::ScrollSpec::default())
                .scroll_margin(ui::ROOM)
                .grow(1.0)
                .shrink()
                .min_h(0.0),
        )
}

/// The open conversation is itself a delegated one.
fn delegated(app: &App, link: &Kept<ListSubagents>, k: &Kit) -> El {
    let mut body =
        col()
            .w_full()
            .items_start()
            .gap(12.0)
            .child(ui::heading(k, "Delegated agent", ""));
    match link {
        Kept::Known(link) => {
            let id = link.parent_thread_id.clone();
            let title = title(app, &id).unwrap_or_else(|| "another conversation".into());
            body = body
                .child(ui::note(k, &format!("Started by “{title}”.")))
                .child(ui::button(
                    k,
                    "agents-parent",
                    "Open parent conversation",
                    ButtonVariant::Neutral,
                    true,
                    move |app, _| app.visit(id.clone()),
                ));
        }
        Kept::Unknown(_) => {
            body = body.child(ui::note(
                k,
                "Another conversation started this one, but this app can’t read the link.",
            ));
        }
    }
    body.child(ui::note(
        k,
        "It has one turn. It can’t edit files, continue after it finishes or start agents of its own.",
    ))
}

/// A conversation's title. An agent or another computer may have written it.
fn title(app: &App, thread_id: &str) -> Option<String> {
    app.shared
        .threads
        .iter()
        .find(|thread| thread.thread_id == thread_id)
        .map(|thread| visible(&thread.title))
}

fn overview(app: &App, thread: &Thread, k: &Kit) -> El {
    let agents = &app.features.work.agents;
    let project = thread.project_id.as_deref();
    let mut body = col().w_full().gap(16.0);
    if !app.owns(thread) {
        body = body.child(ui::heading(
            k,
            "Agents",
            "This conversation runs on another device. Its results and controls are there.",
        ));
        return body.child(linked(app, thread, None, k));
    }
    if !app.allows(SUBAGENT_LIST, project) {
        return ui::empty(
            k,
            "Not permitted",
            "This connection can’t see delegated agents.",
        );
    }
    let count = agents.list.as_ref().map(|list| {
        format!(
            "{} of {} started in this turn.",
            list.children.len(),
            list.limit
        )
    });
    body = body.child(ui::heading(
        k,
        "Agents",
        &format!(
            "Hand part of the work to a separate agent. {}",
            count.unwrap_or_default()
        ),
    ));
    // The limit is known only with the list, so the form waits for it.
    if agents.list.is_some() {
        body = body.child(start(app, thread, k));
    }
    if let Some(problem) = &agents.problem {
        body = body.child(ui::folder_failure(k, problem));
    }
    let known = |failure: &&lil_rune_core::Failure| agents.list.is_some() && app.bannered(failure);
    if let Some(failure) = agents.failure.as_ref().filter(|f| !known(f)) {
        body = body.child(
            col()
                .key("agents-trouble")
                .w_full()
                .items_start()
                .gap(8.0)
                .child(ui::folder_failure(k, failure))
                .child(ui::button(
                    k,
                    "agents-reload",
                    "Try again",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        app.pass("agents-reload", "agents-prompt");
                        agents::load(app);
                    },
                )),
        );
    }
    let link = ListSubagents {
        parent_thread_id: thread.thread_id.clone(),
        parent_turn_id: thread.turn_id.clone(),
    };
    match &agents.list {
        Some(list) => {
            body = body.children(
                list.children
                    .iter()
                    .enumerate()
                    .map(|(index, child)| card(app, thread, &link, index, child, k)),
            );
        }
        None if agents.failure.is_none() => body = body.child(ui::loading(k, "Loading agents")),
        None => {}
    }
    body.child(linked(app, thread, Some(&link.parent_turn_id), k))
}

fn start(app: &App, thread: &Thread, k: &Kit) -> El {
    let agents = &app.features.work.agents;
    if let Some(reason) = agents::blocked(app, thread) {
        let words = if agents.has_words(&thread.thread_id) {
            format!("{reason} What you typed for a new agent is kept.")
        } else {
            reason
        };
        return ui::note(k, &words).key("agents-blocked").role("status");
    }
    let account = thread.account_id.as_ref().map(|id| {
        app.shared
            .accounts
            .iter()
            .find(|account| &account.account_id == id)
            .map_or_else(|| "the same account".into(), |a| visible(&a.name))
    });
    let mut same = words::agent(&thread.agent);
    let model = thread.model.as_deref().map(visible);
    for part in [account, model].into_iter().flatten() {
        same.push_str(&format!(" · {part}"));
    }
    let access = match &thread.access {
        Open::Known(Access::None) => "It has no project access, like this conversation.",
        Open::Known(Access::Read | Access::Edit) => {
            "It can read this project’s files but never change them."
        }
        Open::Unknown(_) => {
            "This conversation’s access is unknown here. The server gives an agent read access at most."
        }
    };
    let id = &thread.thread_id;
    let blank = TextEdit::default();
    let sending = agents.sending.contains(id);
    let unconfirmed = agents::unconfirmed(app, id);
    let ready = agents.has_words(id) && !sending && !unconfirmed;
    let owner = id.clone();
    let mut form = ui::card(k)
        .key("agents-start")
        .role("form")
        .label("Start an agent")
        .child(ui::area(
            TextArea::new(agents.prompt(id).unwrap_or(&blank))
                .label("What should the agent do?")
                .placeholder("What should the agent do?")
                .auto_grow(2, 8)
                .width(None)
                .on_edit(move |app: &mut App| agents::prompt_mut(app, &owner))
                .on_submit(|app: &mut App, _: &mut Tx| agents::start(app))
                .build(k),
            "agents-prompt",
        ))
        .child(
            col().w_full().gap(4.0).child(ui::note(k, &same)).child(ui::note(
                k,
                &format!("It sees only what you write here. {access} It may add to what your account is charged."),
            )),
        );
    if unconfirmed {
        form = form.child(
            ui::note(
                k,
                "An earlier agent may have started. Look for it below, then settle the notice at the top before starting another.",
            )
            .key("unconfirmed"),
        );
    }
    form.child(
        row()
            .key("agents-start-button-row")
            .w_full()
            .justify_end()
            .child(ui::button(
                k,
                "agents-start-button",
                if sending {
                    "Starting…"
                } else {
                    "Start agent"
                },
                ButtonVariant::Contrast,
                ready,
                |app, _| agents::start(app),
            )),
    )
}

fn card(
    app: &App,
    parent: &Thread,
    link: &ListSubagents,
    index: usize,
    child: &Child,
    k: &Kit,
) -> El {
    let agents = &app.features.work.agents;
    let number = index + 1;
    let id = &child.thread_id;
    let mut body = ui::card(k)
        .key(format!("agent-{id}"))
        .role("group")
        .label(format!("Agent {number}"))
        .child(named(
            k,
            title(app, id).unwrap_or_else(|| format!("Agent {number}")),
            &child.status,
        ));
    if let Some(code) = &child.error {
        body = body.child(ui::note(k, &words::problem(code)).key("problem"));
    }
    if child.status == Open::Known(Status::Waiting) {
        body = body.child(
            ui::note(k, "It needs an answer. Open its conversation to respond.")
                .key("needs-answer"),
        );
    }
    if let Some(result) = &child.result {
        body = body.children(outcome(agents, child, result, k));
    }
    let mut line = controls(
        app,
        k,
        link,
        (id, &child.turn_id),
        &child.status,
        &format!("agent {number}"),
        parent,
    );
    if child.result.as_deref().is_some_and(long) {
        line = line.child(more(k, id, agents.expanded.contains(id), number));
    }
    body.child(line)
}

/// A title with its status at the end of the line.
fn named(k: &Kit, title: String, status: &Open<Status>) -> El {
    let (word, _) = ui::status(k, status);
    let spoken = format!("{title}: {}", visible(&word));
    row()
        .key("title")
        .w_full()
        .items_center()
        .gap(12.0)
        .child(
            text(title)
                .font(k.ty.ui_medium)
                .color(k.c.text_base)
                .truncate()
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(
            state(k, status, None)
                .key("status")
                .role("status")
                .label(spoken),
        )
}

/// The result preview. Only a completed turn's text is a finished answer.
fn outcome(agents: &Agents, child: &Child, result: &str, k: &Kit) -> Vec<El> {
    let mut parts = vec![];
    if result.trim().is_empty() {
        if child.status == Open::Known(Status::Completed) {
            parts.push(ui::note(k, "It finished without writing anything.").key("empty"));
        }
        return parts;
    }
    if child.status != Open::Known(Status::Completed) {
        parts.push(ui::note(k, "It didn’t finish, so this may be incomplete.").key("partial"));
    }
    let whole = agents.expanded.contains(&child.thread_id);
    let mut words = text(visible(result.trim_end()))
        .font(k.ty.ui)
        .color(k.c.text_base)
        .w_full()
        .wrap_anywhere()
        .selectable(true);
    if long(result) && !whole {
        words = words.max_lines(PREVIEW);
    }
    parts.push(
        col()
            .key("result")
            .w_full()
            .padding(12.0)
            .radius(k.radius.sm)
            .fill(k.c.bg_base)
            .border(1.0, k.c.border_weak)
            .child(words),
    );
    if child.truncated {
        parts.push(
            ui::note(
                k,
                "The result is cut short here. Open its conversation for all of it.",
            )
            .key("truncated"),
        );
    }
    parts
}

fn long(result: &str) -> bool {
    result.lines().count() > PREVIEW || result.chars().count() > 360
}

fn more(k: &Kit, thread_id: &str, whole: bool, number: usize) -> El {
    let id = thread_id.to_owned();
    let label = if whole { "Show less" } else { "Show all" };
    ui::button(
        k,
        &format!("agent-more-{thread_id}"),
        label,
        ButtonVariant::Ghost,
        true,
        move |app, _| {
            let expanded = &mut agents::state(app).expanded;
            if !expanded.remove(&id) {
                expanded.insert(id.clone());
            }
        },
    )
    .label(format!("{label} of the result from agent {number}"))
    .expanded(whole)
}

fn controls(
    app: &App,
    k: &Kit,
    link: &ListSubagents,
    (thread_id, turn_id): (&str, &str),
    status: &Open<Status>,
    name: &str,
    parent: &Thread,
) -> El {
    let open = thread_id.to_owned();
    let mut line = row().key("controls").w_full().flex_wrap().gap(8.0).child(
        ui::button(
            k,
            &format!("agent-open-{thread_id}"),
            "Open conversation",
            ButtonVariant::Neutral,
            true,
            move |app, _| app.visit(open.clone()),
        )
        .label(format!("Open conversation of {name}")),
    );
    // Another device's agents can only be opened from here.
    if status.activity() == Activity::Active && app.owns(parent) {
        let stopping = app.features.work.agents.stopping.contains(thread_id)
            || *status == Open::Known(Status::Stopping);
        let (link, thread_id, turn_id) = (link.clone(), thread_id.to_owned(), turn_id.to_owned());
        line = line.child(
            ui::button(
                k,
                &format!("agent-stop-{thread_id}"),
                if stopping { "Stopping…" } else { "Stop" },
                ButtonVariant::Ghost,
                !stopping && app.allows(SUBAGENT_CANCEL, parent.project_id.as_deref()),
                move |app, _| agents::stop(app, &link, &thread_id, &turn_id),
            )
            .label(format!("Stop {name}")),
        );
    }
    line
}

/// Agents known only from their synced links: those of other turns, or every
/// one when another device runs the conversation.
fn linked(app: &App, thread: &Thread, except: Option<&str>, k: &Kit) -> El {
    let owned = app.owns(thread);
    let found: Vec<_> = app
        .shared
        .threads
        .iter()
        .filter_map(|child| match agents::parent(child)? {
            Kept::Known(link)
                if link.parent_thread_id == thread.thread_id
                    && except != Some(link.parent_turn_id.as_str()) =>
            {
                Some((child, link))
            }
            _ => None,
        })
        .collect();
    if found.is_empty() {
        return if owned {
            col()
        } else {
            ui::note(k, "No agents are known for it here.")
        };
    }
    let mut list = col().w_full().gap(8.0).key("agents-linked");
    if owned {
        list = list.child(
            text("From earlier turns")
                .font(k.ty.ui_medium)
                .color(k.c.text_muted)
                .role("heading"),
        );
    }
    list.children(found.into_iter().map(|(child, link)| {
        let name = format!("“{}”", words::brief(&child.title));
        let line = col()
            .key(format!("linked-{}", child.thread_id))
            .w_full()
            .gap(8.0)
            .padding(12.0)
            .radius(k.radius.md)
            .border(1.0, k.c.border_weak)
            .child(named(k, visible(&child.title), &child.status));
        line.child(controls(
            app,
            k,
            link,
            (&child.thread_id, &child.turn_id),
            &child.status,
            &name,
            thread,
        ))
    }))
}
