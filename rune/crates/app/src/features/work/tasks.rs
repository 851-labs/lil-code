//! Task definitions, their latest results and one open run history.

use super::{draft::Draft, words};
use crate::{
    App, Hint, Route, Section,
    app::{Confirm, EMPTY, now_ms},
};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::{Activity, Kept, Open},
    protocol::{
        Access, CancelTask, ConfigureTasks, DeleteTask, PauseTask, Status, TaskRunsQuery,
        TaskTrigger, TriggerTask,
        methods::{
            TASK_CANCEL, TASK_CONFIGURE, TASK_DELETE, TASK_LIST, TASK_PAUSE, TASK_RUNS,
            TASK_TRIGGER,
        },
    },
};
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};

const PAGE: usize = 20;
/// The most runs the server returns at once.
const MOST: usize = 100;

#[derive(Clone, Deserialize)]
pub struct TaskList {
    pub enabled: bool,
    pub tasks: Vec<Task>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub task_id: String,
    pub project_id: String,
    pub agent: String,
    pub account_id: Option<String>,
    pub model: Option<String>,
    pub access: Open<Access>,
    pub prompt: String,
    pub trigger: Kept<TaskTrigger>,
    pub paused: bool,
    pub next_due_at: Option<u64>,
    pub run_count: u64,
}

impl Task {
    pub fn event(&self) -> Option<&str> {
        match self.trigger.known()? {
            TaskTrigger::Event { event_type } => Some(event_type),
            TaskTrigger::Schedule { .. } => None,
        }
    }

    /// A schedule with nothing left to run.
    pub fn finished(&self) -> bool {
        self.next_due_at.is_none()
            && matches!(self.trigger, Kept::Known(TaskTrigger::Schedule { .. }))
    }

    /// Resuming starts this one at once.
    fn overdue(&self) -> bool {
        self.next_due_at.is_some_and(|due| due <= now_ms())
    }
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub run_number: u64,
    pub started_at: u64,
    pub event_id: Option<String>,
    pub due_at: Option<u64>,
    pub thread_id: Option<String>,
    pub status: Open<Status>,
    pub error: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct RunPage {
    pub runs: Vec<Run>,
    pub before: Option<u64>,
}

/// The open run history.
#[derive(Default)]
pub struct History {
    pub task_id: String,
    pub page: Option<RunPage>,
    pub failure: Option<Failure>,
    gate: Gate,
    pub loading_earlier: bool,
    /// Why the earlier runs didn't load, for beside their button.
    pub earlier_failure: Option<Failure>,
}

#[derive(Default)]
pub struct Tasks {
    gate: Gate,
    pub list: Option<TaskList>,
    pub failure: Option<Failure>,
    pub latest: HashMap<String, Run>,
    pub latest_failed: HashSet<String>,
    /// Tasks whose latest run still needs a read, one at a time.
    pending: VecDeque<String>,
    latest_gate: Gate,
    pub history: Option<History>,
    /// Actions in flight, such as `pause:<task>`.
    pub busy: HashSet<String>,
    /// The last failed action and the task it belongs to. Empty for all tasks.
    pub problem: Option<(String, Failure)>,
    pub draft: Draft,
}

impl Tasks {
    pub fn settled(&mut self) {
        crate::features::clear(&mut self.draft.failure);
        self.problem.take_if(|(_, failure)| failure.uncertain());
    }

    /// Drop what the server sent. A new task being written stays.
    pub fn forget(&mut self) {
        let mut draft = std::mem::take(&mut self.draft);
        draft.interrupt();
        *self = Self {
            draft,
            ..Self::default()
        };
    }
}

pub fn visible(app: &App) -> bool {
    app.route == Route::Settings(Section::Tasks) && app.allows(TASK_LIST, None)
}

pub fn refresh(app: &mut App, hint: &Hint) {
    let touched = match hint {
        Hint::Everything => true,
        Hint::Project(id) => state(app)
            .list
            .as_ref()
            .is_none_or(|list| list.tasks.iter().any(|task| &task.project_id == id)),
    };
    if touched {
        load(app);
    }
}

pub fn opened(app: &mut App) {
    load(app);
}

pub fn state(app: &mut App) -> &mut Tasks {
    &mut app.features.work.tasks
}

pub fn load(app: &mut App) {
    if !visible(app) {
        return;
    }
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    app.load(TASK_LIST, EMPTY, None, move |app, result| {
        let Some(again) = state(app).gate.finish(ticket) else {
            return;
        };
        match result {
            Ok(list) => loaded(app, list),
            Err(failure) => state(app).failure = Some(failure),
        }
        if again {
            load(app);
        }
    });
}

fn loaded(app: &mut App, list: TaskList) {
    let tasks = state(app);
    tasks.failure = None;
    tasks.latest_failed.clear();
    let ids: HashSet<&String> = list.tasks.iter().map(|task| &task.task_id).collect();
    tasks.latest.retain(|id, _| ids.contains(id));
    if (tasks.history.as_ref()).is_some_and(|open| !ids.contains(&open.task_id)) {
        tasks.history = None;
    }
    // A finished latest run never changes. Read only what's new or unsettled.
    tasks.pending = list
        .tasks
        .iter()
        .filter(|task| {
            task.run_count > 0
                && tasks.latest.get(&task.task_id).is_none_or(|run| {
                    run.run_number < task.run_count || run.status.activity() != Activity::Finished
                })
        })
        .map(|task| task.task_id.clone())
        .collect();
    tasks.list = Some(list);
    load_latest(app);
    load_history(app);
}

fn load_latest(app: &mut App) {
    if !visible(app) || state(app).latest_gate.busy() {
        return;
    }
    let Some(id) = state(app).pending.pop_front() else {
        return;
    };
    let Some(ticket) = state(app).latest_gate.begin() else {
        return;
    };
    let query = TaskRunsQuery {
        task_id: id.clone(),
        before: None,
        limit: Some(1),
    };
    app.load(TASK_RUNS, query, None, move |app, result| {
        if state(app).latest_gate.finish(ticket).is_none() {
            return;
        }
        match result.map(|page: RunPage| page.runs.into_iter().next()) {
            Ok(Some(run)) => {
                state(app).latest.insert(id, run);
            }
            _ => {
                state(app).latest_failed.insert(id);
            }
        }
        load_latest(app);
    });
}

// Run history

pub fn show_history(app: &mut App, task_id: &str) {
    let tasks = state(app);
    let same = (tasks.history.as_ref()).is_some_and(|open| open.task_id == task_id);
    // Dropping the old history drops its gate, so its reads are matched by task.
    tasks.history = (!same).then(|| History {
        task_id: task_id.into(),
        ..History::default()
    });
    load_history(app);
}

fn history<'a>(app: &'a mut App, task_id: &str) -> Option<&'a mut History> {
    let open = state(app).history.as_mut()?;
    (open.task_id == task_id).then_some(open)
}

pub fn load_history(app: &mut App) {
    if !visible(app) {
        return;
    }
    let Some(open) = state(app).history.as_mut() else {
        return;
    };
    let Some(ticket) = open.gate.begin() else {
        return;
    };
    let id = open.task_id.clone();
    // Keep earlier pages the person opened, up to one full reply.
    let shown = open.page.as_ref().map_or(0, |page| page.runs.len());
    let query = TaskRunsQuery {
        task_id: id.clone(),
        before: None,
        limit: Some(shown.clamp(PAGE, MOST)),
    };
    app.load(
        TASK_RUNS,
        query,
        None,
        move |app, result: Result<RunPage, _>| {
            let Some(open) = history(app, &id) else {
                return;
            };
            let Some(again) = open.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(page) => {
                    open.failure = None;
                    let first = page.runs.first().cloned();
                    open.page = Some(page);
                    if let Some(run) = first {
                        state(app).latest.insert(id, run);
                    }
                }
                Err(failure) => open.failure = Some(failure),
            }
            if again {
                load_history(app);
            }
        },
    );
}

pub fn load_earlier(app: &mut App) {
    let Some(open) = state(app).history.as_mut() else {
        return;
    };
    let Some(before) = open.page.as_ref().and_then(|page| page.before) else {
        return;
    };
    if std::mem::replace(&mut open.loading_earlier, true) {
        return;
    }
    open.earlier_failure = None;
    let id = open.task_id.clone();
    let query = TaskRunsQuery {
        task_id: id.clone(),
        before: Some(before),
        limit: Some(PAGE),
    };
    app.load(
        TASK_RUNS,
        query,
        None,
        move |app, result: Result<RunPage, _>| {
            let Some(open) = history(app, &id) else {
                return;
            };
            open.loading_earlier = false;
            match result {
                // A refresh may have replaced the page meanwhile. Join only the
                // page this one continues.
                Ok(earlier) => {
                    if let Some(page) = &mut open.page {
                        if page.before == Some(before) {
                            // One that never started has nothing to open.
                            let mut opens = earlier.runs.iter().filter(|r| r.thread_id.is_some());
                            let next = opens.next().map(|run| run.run_number);
                            page.runs.extend(earlier.runs);
                            page.before = earlier.before;
                            // The button goes away with the last page.
                            if page.before.is_none() {
                                let next = next.map_or_else(
                                    || format!("task-history-{id}"),
                                    |next| format!("run-open-{next}"),
                                );
                                app.follow = Some((next, &["runs-earlier"]));
                            }
                        } else {
                            load_earlier(app);
                        }
                    }
                }
                Err(failure) => {
                    open.earlier_failure = Some(failure);
                    app.keep = Some("runs-earlier");
                }
            }
        },
    );
}

// Actions

/// Mark an action as running. `false` when it already is.
fn start(app: &mut App, action: &str) -> bool {
    let tasks = state(app);
    tasks.problem = None;
    tasks.busy.insert(action.into())
}

fn end<T>(app: &mut App, action: &str, task_id: &str, result: Result<T, Failure>) -> Option<T> {
    let tasks = state(app);
    tasks.busy.remove(action);
    let value = match result {
        Ok(value) => Some(value),
        Err(failure) => {
            tasks.problem = Some((task_id.into(), failure));
            None
        }
    };
    load(app);
    value
}

/// Turning tasks on affects every saved task, so say exactly which start.
pub fn ask_enable(app: &mut App) {
    if state(app).busy.contains("configure") {
        return;
    }
    let list = state(app).list.as_ref();
    let active: Vec<_> = list
        .iter()
        .flat_map(|list| &list.tasks)
        .filter(|task| !task.paused && !task.finished())
        .collect();
    let overdue = active.iter().filter(|task| task.overdue()).count();
    let mut body = String::from(
        "Tasks will start on their own while the server runs on this computer, even when you’re away. \
         Each run uses the account and access saved in the task and may cost money. \
         Anything that needs approval still waits for you.",
    );
    body.push_str(&match active.len() {
        0 => " No saved task is active now.".into(),
        1 => " This includes 1 active task.".to_owned(),
        count => format!(" This includes {count} active tasks."),
    });
    if overdue > 0 {
        body.push_str(&match overdue {
            1 => " One is past its start time, so it’s due right away.".to_owned(),
            count => format!(" {count} are past their start time, so they’re due right away."),
        });
        body.push_str(" A task starts only when nothing else is running in its project. ");
        body.push_str(MISSED);
        if active.iter().any(|task| task.overdue() && once(task)) {
            body.push_str(" A task that was set for one time won’t run again.");
        }
    }
    app.ask(Confirm {
        title: "Let tasks run on their own?".into(),
        body,
        action: "Turn on tasks".into(),
        danger: false,
        run: Box::new(|app| configure(app, true)),
    });
}

pub fn configure(app: &mut App, enabled: bool) {
    if !start(app, "configure") {
        return;
    }
    let input = ConfigureTasks {
        request_id: fresh_id(),
        enabled,
    };
    let label = if enabled {
        "Turn on tasks"
    } else {
        "Turn off tasks"
    };
    app.send(TASK_CONFIGURE, input, None, label, |app, result| {
        end(app, "configure", "", result);
    });
}

/// What happens to a run that comes due while its project is in use.
const MISSED: &str = "Otherwise that run is skipped and still counts.";

/// Whether this runs at one time only.
fn once(task: &Task) -> bool {
    matches!(
        task.trigger,
        Kept::Known(TaskTrigger::Schedule { repeat: None, .. })
    )
}

pub fn resume(app: &mut App, task: &Task) {
    if !task.overdue() {
        return pause(app, task, false);
    }
    let copy = task.clone();
    let mut body = format!(
        "This task’s start time has passed. If tasks are on, it’s due as soon as you resume it, but it starts only when nothing else is running in its project. {MISSED}"
    );
    if once(task) {
        body.push_str(" It’s set for one time, so it won’t run again.");
    }
    app.ask(Confirm {
        title: "Resume and run now?".into(),
        body,
        action: "Resume".into(),
        danger: false,
        run: Box::new(move |app| pause(app, &copy, false)),
    });
}

pub fn pause(app: &mut App, task: &Task, paused: bool) {
    let (id, action) = (task.task_id.clone(), format!("pause:{}", task.task_id));
    if !start(app, &action) {
        return;
    }
    let input = PauseTask {
        request_id: fresh_id(),
        task_id: id.clone(),
        paused,
    };
    let verb = if paused { "Pause" } else { "Resume" };
    let title = words::brief(&task.prompt);
    let label = format!("{verb} “{title}”");
    app.send(TASK_PAUSE, input, None, label, move |app, result| {
        if end(app, &action, &id, result).is_some() {
            app.notify(format!(
                "{} “{title}”",
                if paused { "Paused" } else { "Resumed" }
            ));
        }
    });
}

/// An earlier run of this task may have started.
pub fn unconfirmed(app: &App, task_id: &str) -> bool {
    super::unconfirmed(app, TASK_TRIGGER.name(), &[("taskId", task_id)])
}

/// Send the task's own event. Each press is a new occurrence.
pub fn trigger(app: &mut App, task: &Task) {
    let Some(event_type) = task.event().map(str::to_owned) else {
        return;
    };
    let (id, action) = (task.task_id.clone(), format!("trigger:{}", task.task_id));
    if unconfirmed(app, &id) || !start(app, &action) {
        return;
    }
    let request_id = fresh_id();
    let input = TriggerTask {
        task_id: id.clone(),
        event_type,
        // Kept with the saved request, so a retry can't start a second run.
        event_id: format!("app-{request_id}"),
        request_id,
    };
    let title = words::brief(&task.prompt);
    let label = format!("Run “{title}”");
    app.send(TASK_TRIGGER, input, None, label, move |app, result| {
        if let Some(receipt) = end(app, &action, &id, result) {
            app.notify(format!("Started run {} of “{title}”", receipt.run_number));
        }
    });
}

pub fn ask_delete(app: &mut App, task: &Task) {
    let copy = task.clone();
    app.ask(Confirm {
        title: "Delete this task?".into(),
        body: format!(
            "“{}” won’t run again and its run history leaves this list. Conversations it started stay, and a run in progress keeps going.",
            words::brief(&task.prompt)
        ),
        action: "Delete task".into(),
        danger: true,
        run: Box::new(move |app| {
            // The form takes the place of “New task”.
            let next = if state(app).draft.open {
                "task-prompt"
            } else {
                "task-new"
            };
            app.focus = Some(next.into());
            delete(app, &copy);
        }),
    });
}

fn delete(app: &mut App, task: &Task) {
    let (id, action) = (task.task_id.clone(), format!("delete:{}", task.task_id));
    if !start(app, &action) {
        return;
    }
    let input = DeleteTask {
        request_id: fresh_id(),
        task_id: id.clone(),
    };
    let label = format!("Delete “{}”", words::brief(&task.prompt));
    app.send(TASK_DELETE, input, None, label, move |app, result| {
        if end(app, &action, &id, result).is_some() {
            app.notify("Task deleted");
        }
    });
}

pub fn cancel_run(app: &mut App, task: &Task, run_number: u64) {
    let id = task.task_id.clone();
    let action = format!("cancel:{id}:{run_number}");
    if !start(app, &action) {
        return;
    }
    let input = CancelTask {
        request_id: fresh_id(),
        task_id: id.clone(),
        run_number,
    };
    let label = format!("Stop run {run_number} of “{}”", words::brief(&task.prompt));
    app.send(TASK_CANCEL, input, None, label, move |app, result| {
        if end(app, &action, &id, result).is_some() {
            app.say.push(format!("Run {run_number} stopped"));
            app.follow = Some((format!("task-history-{id}"), &["run-stop"]));
        }
    });
}
