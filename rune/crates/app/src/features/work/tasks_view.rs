//! Settings › Tasks.

use super::{
    draft, draft_view,
    tasks::{self, History, Run, Task, TaskList},
    words,
};
use crate::{
    App,
    app::now_ms,
    features::accounts,
    ui::{self, visible},
};
use lil_rune_core::{
    model::{Activity, Open},
    protocol::{
        Status,
        methods::{
            TASK_CANCEL, TASK_CONFIGURE, TASK_CREATE, TASK_DELETE, TASK_LIST, TASK_PAUSE,
            TASK_TRIGGER,
        },
    },
};
use rune::{Color, Cx, El, col, el, row, text};
use rune_kit::{Badge, BadgeVariant, ButtonVariant, Divider, Kit, Switch};

pub fn section(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    if !app.allows(TASK_LIST, None) {
        return ui::empty(
            k,
            "Tasks need owner access",
            "This connection can’t see or change tasks. Connect as the server’s owner to manage them.",
        );
    }
    let tasks = &app.features.work.tasks;
    let h24 = cx.uses_24_hour_time();
    let mut page = col().w_full().gap(16.0);
    page = page.child(ui::heading(
        k,
        "Tasks",
        "Start a new conversation on a schedule or when an event is sent.",
    ));
    let Some(list) = &tasks.list else {
        return page.child(match &tasks.failure {
            Some(failure) => col()
                .w_full()
                .items_start()
                .gap(8.0)
                .child(ui::failure(k, failure))
                .child(ui::button(
                    k,
                    "tasks-reload",
                    "Try again",
                    ButtonVariant::Neutral,
                    true,
                    |app, _| {
                        app.pass("tasks-reload", "settings-tab-Tasks");
                        tasks::load(app);
                    },
                )),
            None => ui::loading(k, "Loading tasks"),
        });
    };
    let failure = tasks.failure.as_ref();
    if let Some(failure) = failure.filter(|failure| !app.bannered(failure)) {
        page = page
            .child(ui::failure(k, failure).key("tasks-failure"))
            .child(ui::note(k, "This list may be out of date.").key("tasks-stale"));
    }
    page = page.child(consent(app, list, k));
    if let Some((id, failure)) = &tasks.problem
        && !list.tasks.iter().any(|task| &task.task_id == id)
    {
        page = page.child(ui::failure(k, failure).key("tasks-problem"));
    }
    page = page.child(if tasks.draft.open {
        draft_view::form(app, k, cx, layer)
    } else {
        header(app, list, k)
    });
    if list.tasks.is_empty() && !tasks.draft.open {
        return page.child(ui::empty(
            k,
            "No tasks yet",
            if list.enabled {
                "A task can check a project every morning, or react when a build finishes."
            } else {
                "Turn on tasks above to create the first one."
            },
        ));
    }
    page.children(list.tasks.iter().map(|task| card(app, list, task, k, h24)))
}

/// Whether tasks may start at all, and what that means.
fn consent(app: &App, list: &TaskList, k: &Kit) -> El {
    let enabled = list.enabled;
    ui::card(k)
        .key("tasks-consent")
        .child(toggle(
            k,
            "tasks-enabled",
            "Run tasks on this computer",
            "",
            enabled,
            // Still on while it works, so it keeps focus. A second press waits.
            app.allows(TASK_CONFIGURE, None),
            move |app| {
                if enabled {
                    tasks::configure(app, false);
                } else {
                    tasks::ask_enable(app);
                }
            },
        ))
        .child(ui::note(
            k,
            if enabled {
                "Tasks start on their own while the server runs here. They can’t approve their own requests. Turning this off stops new runs, not one in progress."
            } else {
                "Off. Nothing starts on its own, and new tasks can’t be added. Saved tasks are kept."
            },
        ))
        .child(ui::note(
            k,
            "Tasks and this setting stay on this computer. The conversations they start appear on your paired devices.",
        ))
}

/// A setting with its switch at the end of the line.
pub fn toggle(
    k: &Kit,
    key: &str,
    label: &str,
    detail: &str,
    on: bool,
    enabled: bool,
    press: impl Fn(&mut App) + 'static,
) -> El {
    let mut words = col().gap(2.0).grow(1.0).shrink().min_w(0.0).child(
        text(label.to_owned())
            .font(k.ty.ui_medium)
            .color(k.c.text_base)
            .w_full()
            .wrap_anywhere(),
    );
    let switch = Switch::new(on)
        .label(label.to_owned())
        .hide_label()
        .key(key.to_owned())
        .disabled(!enabled)
        .on_toggle(press);
    if !detail.is_empty() {
        words = words.child(ui::note(k, detail));
    }
    row()
        .w_full()
        .items_center()
        .gap(16.0)
        .child(words)
        .child(switch.build(k).min_h(24.0))
}

fn header(app: &App, list: &TaskList, k: &Kit) -> El {
    let count = match list.tasks.len() {
        0 => String::new(),
        1 => "1 task".into(),
        count => format!("{count} tasks"),
    };
    let full = list.tasks.len() >= 64;
    row()
        .key("tasks-header")
        .w_full()
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(
            text(if full {
                "64 tasks, the most this server keeps".into()
            } else {
                count
            })
            .font(k.ty.ui)
            .color(k.c.text_muted),
        )
        .child(ui::button(
            k,
            "task-new",
            "New task",
            ButtonVariant::Contrast,
            list.enabled && !full && app.allows(TASK_CREATE, None),
            |app, _| draft::open(app),
        ))
}

fn card(app: &App, list: &TaskList, task: &Task, k: &Kit, h24: bool) -> El {
    let tasks = &app.features.work.tasks;
    let id = &task.task_id;
    let name = words::brief(&task.prompt);
    let project = app
        .project(&task.project_id)
        .map_or_else(|| "Unknown project".into(), |p| visible(&p.name));
    // Only the name is heard on a button, and prompts can be the same.
    let twins = list.tasks.iter();
    let name = if twins
        .filter(|other| words::brief(&other.prompt) == name)
        .count()
        > 1
    {
        format!("{name}, {project}, {}", words::schedule(&task.trigger, h24))
    } else {
        name
    };
    let (badge, variant) = match () {
        () if task.paused => ("Paused", BadgeVariant::Neutral),
        () if task.finished() => ("Finished", BadgeVariant::Neutral),
        () if task.trigger.known().is_none() => ("Unknown", BadgeVariant::Warning),
        () if !list.enabled => ("Off", BadgeVariant::Neutral),
        () => ("Active", BadgeVariant::Success),
    };
    let open = tasks.history.as_ref().filter(|open| &open.task_id == id);
    let mut body = ui::card(k)
        .key(format!("task-{id}"))
        .role("group")
        .label(name.clone())
        .child(
            row()
                .w_full()
                .items_center()
                .gap(12.0)
                .child(
                    text(words::title(&task.prompt))
                        .font(k.ty.ui_medium)
                        .color(k.c.text_base)
                        .truncate()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(Badge::new(badge).variant(variant).non_live().build(k)),
        )
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(ui::note(k, &words::schedule(&task.trigger, h24)))
                .child(ui::note(
                    k,
                    &format!(
                        "{project} · {} · {}",
                        words::agent(&task.agent),
                        access(task)
                    ),
                )),
        )
        .child(facts(app, list, task, k, h24))
        .child(actions(app, list, task, &name, open.is_some(), k).key("actions"));
    if tasks::unconfirmed(app, id) {
        body = body.child(
            ui::note(
                k,
                "An earlier run may have started. Check its runs, then settle the notice at the top before running it again.",
            )
            .key("unconfirmed"),
        );
    }
    if let Some((owner, failure)) = &tasks.problem
        && owner == id
    {
        body = body.child(ui::failure(k, failure));
    }
    if let Some(open) = open {
        body = body
            .child(Divider::horizontal().build(k))
            .child(details(app, task, k))
            .child(history(app, task, open, k, h24));
    }
    body
}

fn access(task: &Task) -> String {
    match &task.access {
        Open::Known(access) => words::access(*access).into(),
        Open::Unknown(name) => format!("Unknown access ({})", visible(name)),
    }
}

/// Next run and last result.
fn facts(app: &App, list: &TaskList, task: &Task, k: &Kit, h24: bool) -> El {
    let next = match task.next_due_at {
        Some(due) => {
            let time = words::at(due, h24);
            if task.paused {
                format!("{time}, once resumed")
            } else if !list.enabled {
                format!("{time}, once tasks are on")
            } else {
                time
            }
        }
        None if task.event().is_some() => "When the event is sent".into(),
        None if task.finished() => "None left".into(),
        None => "Unknown".into(),
    };
    let last = match app.features.work.tasks.latest.get(&task.task_id) {
        Some(run) => state(
            k,
            &run.status,
            Some(&format!("{} ago", ui::ago(run.started_at, now_ms())).replace("now ago", "now")),
        ),
        None if app
            .features
            .work
            .tasks
            .latest_failed
            .contains(&task.task_id) =>
        {
            let id = task.task_id.clone();
            let key = format!("task-latest-{id}");
            row()
                .items_center()
                .gap(8.0)
                .child(text("Didn’t load").font(k.ty.ui).color(k.c.text_muted))
                .child(
                    ui::button(
                        k,
                        &key.clone(),
                        "Try again",
                        ButtonVariant::Ghost,
                        true,
                        move |app, _| {
                            app.pass(&key, format!("task-history-{id}"));
                            tasks::load(app);
                        },
                    )
                    .label(format!(
                        "Try again to load the last run: {}",
                        words::brief(&task.prompt)
                    )),
                )
        }
        None => text(if task.run_count == 0 {
            "Never run"
        } else {
            "Loading…"
        })
        .font(k.ty.ui)
        .color(k.c.text_muted),
    };
    let fact = |label: &str, value: El| {
        row()
            .w_full()
            .items_start()
            .gap(8.0)
            .child(
                text(label.to_owned())
                    .font(k.ty.ui)
                    .color(k.c.text_muted)
                    .w(64.0),
            )
            .child(value.grow(1.0).shrink().min_w(0.0))
    };
    col()
        .w_full()
        .gap(4.0)
        .child(fact(
            "Next run",
            text(next)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .wrap_anywhere(),
        ))
        .child(fact("Last run", last))
}

/// A run's status as a dot and words. Unknown ones keep the server's name.
pub fn state(k: &Kit, status: &Open<Status>, after: Option<&str>) -> El {
    let (label, _) = ui::status(k, status);
    let mut line = row()
        .items_center()
        .gap(6.0)
        .child(el().size(6.0, 6.0).radius(3.0).fill(dot(k, status)))
        .child(text(visible(&label)).font(k.ty.ui).color(k.c.text_base));
    if let Some(after) = after {
        line = line.child(
            text(format!("· {after}"))
                .font(k.ty.ui)
                .color(k.c.text_muted),
        );
    }
    line
}

fn dot(k: &Kit, status: &Open<Status>) -> Color {
    match status {
        Open::Known(Status::Running) => k.c.info.icon,
        Open::Known(Status::Waiting) => k.c.warning.icon,
        Open::Known(Status::Completed) => k.c.success.icon,
        Open::Known(Status::Failed | Status::Interrupted) => k.c.danger.icon,
        Open::Known(Status::Stopping | Status::Cancelled) | Open::Unknown(_) => k.c.icon_faint,
    }
}

fn actions(app: &App, list: &TaskList, task: &Task, name: &str, open: bool, k: &Kit) -> El {
    let busy = |action: &str| {
        let key = format!("{action}:{}", task.task_id);
        app.features.work.tasks.busy.contains(&key)
    };
    let id = &task.task_id;
    let mut line = row().w_full().flex_wrap().gap(8.0);
    if task.event().is_some() {
        let copy = task.clone();
        line = line.child(
            ui::button(
                k,
                &format!("task-run-{id}"),
                "Run now",
                ButtonVariant::Neutral,
                list.enabled
                    && !task.paused
                    && !busy("trigger")
                    && !tasks::unconfirmed(app, id)
                    && app.allows(TASK_TRIGGER, None),
                move |app, _| tasks::trigger(app, &copy),
            )
            .label(format!("Run now: {name}")),
        );
        // Programs that trigger it need the ID, which is nowhere else.
        let copied = id.clone();
        line = line.child(
            ui::button(
                k,
                &format!("task-copy-{id}"),
                "Copy task ID",
                ButtonVariant::Ghost,
                true,
                move |app, tx| {
                    tx.copy(copied.clone());
                    app.notify("Task ID copied");
                },
            )
            .label(format!("Copy task ID: {name}")),
        );
    }
    if !task.finished() {
        let (copy, paused) = (task.clone(), task.paused);
        let verb = if paused { "Resume" } else { "Pause" };
        line = line.child(
            ui::button(
                k,
                &format!("task-pause-{id}"),
                verb,
                ButtonVariant::Neutral,
                !busy("pause") && app.allows(TASK_PAUSE, None),
                move |app, _| {
                    if paused {
                        tasks::resume(app, &copy);
                    } else {
                        tasks::pause(app, &copy, true);
                    }
                },
            )
            .label(format!("{verb}: {name}")),
        );
    }
    let toggled = id.clone();
    let words = if open { "Hide runs" } else { "Show runs" };
    let copy = task.clone();
    line.child(
        ui::button(
            k,
            &format!("task-history-{id}"),
            words,
            ButtonVariant::Ghost,
            true,
            move |app, _| tasks::show_history(app, &toggled),
        )
        .label(format!("{words}: {name}"))
        .expanded(open),
    )
    .child(
        ui::button(
            k,
            &format!("task-delete-{id}"),
            "Delete",
            ButtonVariant::Ghost,
            !busy("delete") && app.allows(TASK_DELETE, None),
            move |app, _| tasks::ask_delete(app, &copy),
        )
        .label(format!("Delete: {name}")),
    )
}

fn details(app: &App, task: &Task, k: &Kit) -> El {
    let account = task.account_id.as_ref().map(|id| {
        app.shared
            .accounts
            .iter()
            .find(|account| &account.account_id == id)
            .map_or_else(
                || {
                    if accounts::known(app) == Some(true) {
                        "an account that’s no longer listed".into()
                    } else {
                        "an account whose details didn’t load".into()
                    }
                },
                |account| visible(&account.name),
            )
    });
    let mut words = match account {
        Some(name) => format!("Uses {name}"),
        None => "Uses no account".into(),
    };
    words.push_str(&match &task.model {
        Some(model) => format!(" with the model {}.", visible(model)),
        None => " with the agent’s default model.".into(),
    });
    if matches!(
        task.trigger.known(),
        Some(lil_rune_core::protocol::TaskTrigger::Schedule { .. })
    ) {
        words.push_str(" The server starts it on schedule. It can’t be started by hand.");
    }
    let mut body = col().w_full().gap(8.0);
    // The card's title already is a one-line prompt, unless it was cut.
    if task.prompt.trim() != words::brief(&task.prompt) {
        body = body.child(ui::block(
            k,
            "prompt",
            "Prompt",
            ui::exact(&task.prompt),
            260.0,
            k.c.bg_deep,
        ));
    }
    body.child(ui::note(k, &words))
}

fn history(app: &App, task: &Task, open: &History, k: &Kit, h24: bool) -> El {
    let mut list = col()
        .w_full()
        .gap(4.0)
        .key(format!("runs-{}", task.task_id))
        .role("list")
        .label("Runs");
    if let Some(failure) = &open.failure {
        list = list.child(ui::failure(k, failure));
    }
    let Some(page) = &open.page else {
        return if open.failure.is_some() {
            list
        } else {
            list.child(ui::loading(k, "Loading runs"))
        };
    };
    if page.runs.is_empty() {
        return list.child(ui::note(k, "This task hasn’t run yet."));
    }
    list = list.children(page.runs.iter().map(|run| run_row(app, task, run, k, h24)));
    if page.before.is_some() {
        if let Some(failure) = &open.earlier_failure {
            list = list.child(ui::failure(k, failure).key("earlier-failure"));
        }
        list = list.child(row().key("runs-earlier-row").child(ui::button(
            k,
            "runs-earlier",
            if open.loading_earlier {
                "Loading…"
            } else {
                "Show earlier runs"
            },
            ButtonVariant::Ghost,
            !open.loading_earlier,
            |app, _| tasks::load_earlier(app),
        )));
    }
    list
}

fn run_row(app: &App, task: &Task, run: &Run, k: &Kit, h24: bool) -> El {
    let number = run.run_number;
    let mut detail = format!("Run {number} · {}", words::at(run.started_at, h24));
    if let Some(event) = &run.event_id {
        // The app's own IDs mean nothing to a person.
        if !event.starts_with("app-") {
            detail.push_str(&format!(" · event {}", visible(event)));
        }
    } else if let Some(due) = run.due_at
        && run.started_at.saturating_sub(due) > 60_000
    {
        detail.push_str(&format!(" · was due {}", words::at(due, h24)));
    }
    let mut about = col()
        .gap(2.0)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(state(k, &run.status, None))
        .child(ui::note(k, &detail));
    if let Some(code) = &run.error {
        about = about.child(ui::note(k, &words::problem(code)));
    }
    if run.thread_id.is_none() {
        about = about.child(ui::note(
            k,
            "It never started, so there is no conversation.",
        ));
    }
    let mut line = row()
        .key(format!("run-{number}"))
        .role("listitem")
        .label(format!(
            "Run {number}, {}",
            visible(&ui::status(k, &run.status).0)
        ))
        .w_full()
        .items_center()
        .gap(8.0)
        .py(6.0)
        .child(about);
    if run.status.activity() == Activity::Active {
        let action = format!("cancel:{}:{number}", task.task_id);
        let stopping = app.features.work.tasks.busy.contains(&action)
            || run.status == Open::Known(Status::Stopping);
        let copy = task.clone();
        line = line.child(
            row().key("run-stop").child(
                ui::button(
                    k,
                    &format!("run-stop-{number}"),
                    if stopping { "Stopping…" } else { "Stop" },
                    ButtonVariant::Neutral,
                    !stopping && app.allows(TASK_CANCEL, None),
                    move |app, _| tasks::cancel_run(app, &copy, number),
                )
                .label(format!("Stop run {number}")),
            ),
        );
    }
    if let Some(thread) = run.thread_id.clone() {
        line = line.child(
            ui::button(
                k,
                &format!("run-open-{number}"),
                "Open",
                ButtonVariant::Ghost,
                true,
                move |app, _| app.visit(thread.clone()),
            )
            .label(format!("Open the conversation from run {number}")),
        );
    }
    line
}
