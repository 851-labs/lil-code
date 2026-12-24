//! The new task form.

use super::{
    draft::{self, Draft, Kind, Problems, UNITS},
    tasks,
    tasks_view::toggle,
    words,
};
use crate::ui::Marked as _;
use crate::{
    App, Section,
    app::now_ms,
    features::{accounts, sidebar},
    ui::{self, visible},
};
use lil_rune_core::protocol::{Access, TaskTrigger, methods::TASK_CREATE};
use rune::{Cx, El, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, DateTimeField, DateValue, HourCycle, Kit, RadioGroup, RadioItem,
    SegmentedControl, Select, SelectAppearance, SelectOption, SelectState, TextArea, TextInput,
};

fn edit(app: &mut App) -> &mut Draft {
    &mut tasks::state(app).draft
}

pub fn form(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    let draft = &app.features.work.tasks.draft;
    let h24 = cx.uses_24_hour_time();
    let now = now_ms();
    let problems = if draft.tried {
        draft.input(app, now).err().unwrap_or_default()
    } else {
        Box::default()
    };
    let mut form = ui::card(k)
        .key("task-form")
        .role("form")
        .label("New task")
        .gap(18.0)
        .child(
            text("New task")
                .font(k.ty.body_medium)
                .color(k.c.text_base)
                .role("heading"),
        )
        .child(
            ui::Field::new(
                "Prompt",
                ui::area(
                    TextArea::new(&draft.prompt)
                        .label("Prompt")
                        .placeholder("Summarize what changed since yesterday")
                        .auto_grow(3, 10)
                        .return_inserts_newline(true)
                        .invalid(problems.prompt.is_some())
                        .width(None)
                        .on_edit(|app: &mut App| &mut edit(app).prompt)
                        .build(k),
                    "task-prompt",
                ),
            )
            .hint("Every run starts a new conversation with exactly these words.")
            .error(problems.prompt.as_deref())
            .build(k),
        )
        .child(where_it_runs(app, k, layer, &problems))
        .child(access(draft, k))
        .child(when(draft, k, layer, &problems, h24, now));
    form = form.child(toggle(
        k,
        "task-paused",
        "Create it paused",
        "Nothing runs until you resume it.",
        draft.paused,
        true,
        |app| {
            let draft = edit(app);
            draft.paused = !draft.paused;
        },
    ));
    if let Some(failure) = &draft.failure {
        form = form.child(ui::failure(k, failure));
    }
    let unconfirmed = draft::unconfirmed(app);
    if unconfirmed {
        form = form.child(ui::note(
            k,
            "An earlier request may already have made this task. Look for it below and resolve the notice at the top before creating another.",
        ));
    }
    let on = (app.features.work.tasks.list.as_ref()).is_some_and(|list| list.enabled);
    if !on {
        form = form.child(ui::note(
            k,
            "Tasks are off, so this can’t be created yet. Turn them on above. Your words stay here.",
        ));
    }
    // What was sent is what's on screen until the server answers.
    if draft.sending {
        form = form.inert();
    }
    form.child(
        row()
            .key("task-cancel-row")
            .w_full()
            .gap(8.0)
            .justify_end()
            .child(ui::button(
                k,
                "task-cancel",
                "Cancel",
                ButtonVariant::Ghost,
                !draft.sending,
                |app, _| draft::cancel(app),
            ))
            .child(ui::button(
                k,
                "task-create",
                if draft.sending {
                    "Creating…"
                } else {
                    "Create task"
                },
                ButtonVariant::Contrast,
                !draft.sending && !unconfirmed && on && app.allows(TASK_CREATE, None),
                |app, _| draft::create(app),
            )),
    )
}

type Menu = (&'static str, &'static str, &'static str);

/// A dropdown that fills its field, from its key, label and placeholder.
fn menu(
    k: &Kit,
    layer: &mut Vec<El>,
    (key, label, placeholder): Menu,
    options: Vec<SelectOption>,
    current: Option<&str>,
    (state, access): (&SelectState, fn(&mut App) -> &mut SelectState),
    choose: fn(&mut App, &str),
) -> El {
    Select::options(key, options)
        .marked(k)
        .label(label)
        .placeholder(placeholder)
        .current(current)
        .appearance(SelectAppearance::Field)
        .fill()
        .open_state(state, access)
        .on_choose(move |app: &mut App, id: &str, _: &mut Tx| choose(app, id))
        .build(k, layer)
}

fn where_it_runs(app: &App, k: &Kit, layer: &mut Vec<El>, problems: &Problems) -> El {
    let draft = &app.features.work.tasks.draft;
    let projects = draft::usable_projects(app);
    let project = if let Some(unread) = sidebar::projects_unread(app, k) {
        unread
    } else if projects.is_empty() {
        missing(
            k,
            "Project",
            "Tasks need a trusted project with a folder on this computer.",
            "Open projects",
            Section::Projects,
        )
    } else {
        let options = projects
            .iter()
            .map(|p| SelectOption::new(p.project_id.clone(), visible(&p.name)))
            .collect();
        ui::Field::new(
            "Project",
            menu(
                k,
                layer,
                ("task-project", "Project", "Choose a project"),
                options,
                draft.project.as_deref(),
                (&draft.project_menu, |app| &mut edit(app).project_menu),
                |app, id| edit(app).choose_project(id),
            ),
        )
        .error(problems.project.as_deref())
        .build(k)
    };
    let agents = draft::agents(app);
    let agent = ui::Field::new(
        "Agent",
        menu(
            k,
            layer,
            (
                "task-agent",
                "Agent",
                if agents.is_empty() && accounts::known(app) != Some(true) {
                    "Agents didn’t load"
                } else if agents.is_empty() {
                    "No agent can run tasks here"
                } else {
                    "Choose an agent"
                },
            ),
            agents
                .iter()
                .map(|id| SelectOption::new(id.clone(), words::agent(id)))
                .collect(),
            draft.agent.as_deref(),
            (&draft.agent_menu, |app| &mut edit(app).agent_menu),
            |app, id| edit(app).choose_agent(id),
        ),
    )
    .hint("Only agents that can work without a sign-in window are listed.")
    .error(problems.agent.as_deref())
    .build(k);
    let mut fields = col().w_full().gap(18.0).child(project).child(agent);
    let Some(agent) = draft.agent.as_deref() else {
        return fields;
    };
    let accounts = draft::accounts(app, agent);
    let required = draft::needs_account(agent);
    if required && accounts.is_empty() {
        fields = fields.child(missing(
            k,
            "Account",
            &format!(
                "{} tasks need an account with an API key. A subscription sign-in can’t be used unattended.",
                words::agent(agent)
            ),
            "Open accounts",
            Section::Accounts,
        ));
    } else if !accounts.is_empty() {
        let mut options = vec![];
        if !required {
            options.push(SelectOption::new("", "No account"));
        }
        options.extend(
            accounts
                .iter()
                .map(|a| SelectOption::new(a.account_id.clone(), visible(&a.name))),
        );
        let current = draft
            .account
            .as_deref()
            .or_else(|| (!required).then_some(""));
        let control = menu(
            k,
            layer,
            ("task-account", "Account", "Choose an account"),
            options,
            current,
            (&draft.account_menu, |app| &mut edit(app).account_menu),
            |app, id| edit(app).account = (!id.is_empty()).then(|| id.into()),
        );
        fields = fields.child(
            ui::Field::new("Account", control).hint("Runs are billed to this account. Changing your defaults later doesn’t change the task.").error(problems.account.as_deref())
                .build(k),
        );
    }
    let opencode = agent == "opencode";
    // Only what a check in Settings listed. Any other name can be typed.
    let listed = app
        .features
        .accounts
        .models(agent, draft.account.as_deref());
    if !listed.is_empty() {
        let options = listed
            .iter()
            .map(|found| SelectOption::new(found.id.clone(), visible(&found.id)))
            .collect();
        let control = menu(
            k,
            layer,
            ("task-models", "Listed models", "Choose from the last check"),
            options,
            Some(draft.model.text.trim()).filter(|id| listed.iter().any(|found| found.id == *id)),
            (&draft.model_menu, |app| &mut edit(app).model_menu),
            |app, id| edit(app).model = rune::TextEdit::new(id),
        );
        fields = fields.child(ui::field(k, "Listed models", control));
    }
    fields.child(
        ui::Field::new(
            "Model",
            TextInput::new(&draft.model)
                .label("Model")
                .placeholder(if opencode { "openai/…" } else { "Default" })
                .width(None)
                .invalid(problems.model.is_some())
                .on_edit(|app: &mut App| &mut edit(app).model)
                .build(k)
                .key("task-model"),
        )
        .hint(if opencode {
            "Required. It starts with openai/."
        } else {
            "Leave this empty to use the agent’s own default."
        })
        .error(problems.model.as_deref())
        .build(k),
    )
}

fn missing(k: &Kit, label: &str, words: &str, action: &str, section: Section) -> El {
    ui::field(
        k,
        label,
        col()
            .w_full()
            .items_start()
            .gap(8.0)
            .child(ui::note(k, words))
            .child(ui::button(
                k,
                &format!("task-missing-{section:?}"),
                action,
                ButtonVariant::Neutral,
                true,
                move |app, _| app.open_settings(section),
            )),
    )
}

fn access(draft: &Draft, k: &Kit) -> El {
    let mut group = RadioGroup::new()
        .key("task-access")
        .label("Access")
        .hide_label();
    for (value, label, detail) in [
        (
            Access::None,
            "No project access",
            "The agent sees only the prompt.",
        ),
        (
            Access::Read,
            "Read only",
            "The agent can look at the project but not change it.",
        ),
        (
            Access::Edit,
            "Edit and run",
            "The agent asks before each edit or command. A run waits until you answer, and holds the project meanwhile.",
        ),
    ] {
        group = group.item(
            RadioItem::new(label, draft.access == value)
                .description(detail)
                .on_select(move |app: &mut App| edit(app).access = value),
        );
    }
    ui::field(k, "Access", group.build(k))
}

fn when(
    draft: &Draft,
    k: &Kit,
    layer: &mut Vec<El>,
    problems: &Problems,
    h24: bool,
    now: u64,
) -> El {
    let kinds = SegmentedControl::new(
        &["On a schedule", "On an event"],
        Some(usize::from(draft.kind == Kind::Event)),
    )
    .label("When it runs")
    .on_pick(|app: &mut App, index: usize, _: &mut Tx| {
        edit(app).kind = if index == 1 {
            Kind::Event
        } else {
            Kind::Schedule
        };
    })
    .build(k)
    .key("task-kind");
    let mut part = col()
        .w_full()
        .gap(18.0)
        .child(ui::field(k, "When it runs", row().child(kinds)));
    if draft.kind == Kind::Event {
        return part.child(
            ui::Field::new("Event name", TextInput::new(&draft.event)
                        .label("Event name")
                        .placeholder("build.done")
                        .width(None)
                        .invalid(problems.event.is_some())
                        .on_edit(|app: &mut App| &mut edit(app).event)
                        .build(k)
                        .key("task-event")).hint("Press Run now, or have a program call task.trigger with this name, the task’s ID and a new event ID each time. It needs the owner token. There’s no webhook.").error(problems.event.as_deref())
                .build(k).key("event-field"),
        );
    }
    let today = rune::LocalTime::at(i64::try_from(now).unwrap_or_default());
    let mut start = DateTimeField::new(&draft.start)
        .key("task-start")
        .label("First run")
        .large()
        .hour_cycle(if h24 { HourCycle::H24 } else { HourCycle::H12 })
        .invalid(problems.start.is_some())
        .on_edit(|app: &mut App| &mut edit(app).start);
    if let Some(today) = DateValue::new(today.year, today.month as u8, today.day as u8) {
        start = start.today(today);
    }
    part = part
        .child(
            ui::Field::new("First run", start.build_with_picker(k, layer))
                .hint("In this computer’s time zone.")
                .error(problems.start.as_deref())
                .build(k)
                .key("start-field"),
        )
        .child(toggle(
            k,
            "task-repeat",
            "Repeat",
            "",
            draft.repeat,
            true,
            |app| {
                let draft = edit(app);
                draft.repeat = !draft.repeat;
            },
        ));
    if draft.repeat {
        part = part.child(repeat(draft, k, layer, problems));
    }
    match draft.trigger(now) {
        Ok(trigger) => part.child(preview(k, &trigger, h24)),
        Err(_) => part,
    }
}

fn repeat(draft: &Draft, k: &Kit, layer: &mut Vec<El>, problems: &Problems) -> El {
    let number = |edit_: &rune::TextEdit,
                  key: &str,
                  label: &str,
                  problem: &Option<String>,
                  access: fn(&mut App) -> &mut rune::TextEdit| {
        TextInput::new(edit_)
            .label(label)
            .width(Some(72.0))
            .invalid(problem.is_some())
            .on_edit(access)
            .build(k)
            .append_control_description(problem.as_deref().unwrap_or_default())
            .key(key.to_owned())
    };
    let units = UNITS.map(|(id, label, _)| SelectOption::new(id, label));
    let unit = Select::options("task-unit", units)
        .marked(k)
        .label("Unit")
        .current(Some(&draft.unit))
        .appearance(SelectAppearance::Field)
        .width(120.0)
        .open_state(&draft.unit_menu, |app: &mut App| &mut edit(app).unit_menu)
        .on_choose(|app: &mut App, id: &str, _: &mut Tx| edit(app).unit = id.into())
        .build(k, layer);
    col()
        .w_full()
        .gap(18.0)
        .child(
            ui::Field::new(
                "Repeat every",
                row()
                    .gap(8.0)
                    .child(number(
                        &draft.every,
                        "task-every",
                        "Repeat every",
                        &problems.every,
                        |app| &mut edit(app).every,
                    ))
                    .child(unit),
            )
            .hint("A day is always 24 hours, so the local time shifts when clocks change.")
            .error(problems.every.as_deref())
            .build(k),
        )
        .child(
            ui::Field::new(
                "Total runs",
                row().child(number(
                    &draft.runs,
                    "task-runs",
                    "Total runs",
                    &problems.runs,
                    |app| &mut edit(app).runs,
                )),
            )
            .hint("Every schedule ends. Runs that couldn’t start count too.")
            .error(problems.runs.as_deref())
            .build(k),
        )
}

/// What the chosen schedule means, before it's saved.
fn preview(k: &Kit, trigger: &TaskTrigger, h24: bool) -> El {
    let TaskTrigger::Schedule { due_at, repeat } = trigger else {
        return col();
    };
    let words = match repeat {
        None => format!("Runs once, {}.", words::at(*due_at, h24)),
        Some(repeat) => format!(
            "Runs {}, then every {}. The last of {} runs is {}.",
            words::at(*due_at, h24),
            words::every(repeat.interval_seconds),
            repeat.max_runs,
            words::at(words::last_due(*due_at, repeat), h24)
        ),
    };
    col()
        .key("task-preview")
        .role("status")
        .label(words.clone())
        .w_full()
        .padding(12.0)
        .radius(k.radius.sm)
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_weak)
        .child(
            text(words)
                .font(k.ty.ui)
                .color(k.c.text_base)
                .w_full()
                .wrap(),
        )
}
