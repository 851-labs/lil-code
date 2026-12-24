//! A new task: what the person typed, and whether the server would take it.

use super::{tasks, words};
use crate::{App, app::now_ms, ui};
use lil_rune_core::{
    Failure, fresh_id,
    protocol::{
        Access, Account, AccountAuth, CreateTask, CredentialStatus, ProjectView, TaskRepeat,
        TaskTrigger, methods::TASK_CREATE,
    },
};
use rune::{TextEdit, Tx};
use rune_kit::{DateTimeFieldState, SelectState};

/// The agents that can run without anyone present. The rest need a native
/// sign-in, which tasks can't use.
const AGENTS: [&str; 3] = ["fake", "codex", "opencode"];
const MAX_PROMPT: usize = 128 * 1024;
const MAX_TIME: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Schedule,
    Event,
}

pub const UNITS: [(&str, &str, u64); 4] = [
    ("minute", "Minutes", 60),
    ("hour", "Hours", 3600),
    ("day", "Days", 86_400),
    ("week", "Weeks", 604_800),
];

#[derive(Default)]
pub struct Draft {
    pub open: bool,
    pub prompt: TextEdit,
    pub project: Option<String>,
    pub agent: Option<String>,
    pub account: Option<String>,
    pub model: TextEdit,
    pub access: Access,
    pub kind: Kind,
    pub start: DateTimeFieldState,
    pub repeat: bool,
    pub every: TextEdit,
    pub unit: String,
    pub runs: TextEdit,
    pub event: TextEdit,
    pub paused: bool,
    pub project_menu: SelectState,
    pub agent_menu: SelectState,
    pub account_menu: SelectState,
    pub model_menu: SelectState,
    pub unit_menu: SelectState,
    /// The month the calendar shows, and whether focus is in it.
    pub calendar: Option<(i32, u8, bool)>,
    /// Show what's missing only after the first try.
    pub tried: bool,
    pub sending: bool,
    pub failure: Option<Failure>,
    /// The request last sent, and what was chosen then.
    pub sent: Option<(String, String)>,
}

/// What's wrong with each part of a draft.
#[derive(Default, PartialEq, Eq, Debug)]
pub struct Problems {
    pub prompt: Option<String>,
    pub project: Option<String>,
    pub agent: Option<String>,
    pub account: Option<String>,
    pub model: Option<String>,
    pub start: Option<String>,
    pub every: Option<String>,
    pub runs: Option<String>,
    pub event: Option<String>,
}

impl Problems {
    /// The first field to fix, by its key.
    fn first(&self) -> Option<&'static str> {
        let fields = [
            (&self.prompt, "task-prompt"),
            (&self.project, "task-project"),
            (&self.agent, "task-agent"),
            (&self.account, "task-account"),
            (&self.model, "task-model"),
            (&self.event, "task-event"),
            (&self.start, "task-start"),
            (&self.every, "task-every"),
            (&self.runs, "task-runs"),
        ];
        let first = fields.into_iter().find(|(problem, _)| problem.is_some());
        first.map(|(_, key)| key)
    }
}

pub fn open(app: &mut App) {
    let projects = usable_projects(app);
    let project = match projects.as_slice() {
        [only] => Some(only.project_id.clone()),
        _ => None,
    };
    let agent = match agents(app).as_slice() {
        [only] => Some(only.clone()),
        _ => None,
    };
    tasks::state(app).draft = Draft {
        open: true,
        project,
        agent,
        start: DateTimeFieldState::new(words::next_hour(now_ms())),
        every: typed("1"),
        unit: "day".into(),
        runs: typed("7"),
        ..Draft::default()
    };
    app.focus = Some("task-prompt".into());
}

pub fn cancel(app: &mut App) {
    tasks::state(app).draft = Draft::default();
    app.focus = Some("task-new".into());
}

fn typed(words: &str) -> TextEdit {
    let mut edit = TextEdit::default();
    edit.insert(words);
    edit
}

/// Projects a task can run in: trusted, with a folder on this computer.
pub fn usable_projects(app: &App) -> Vec<&ProjectView> {
    app.shared
        .projects
        .iter()
        .filter(|project| project.trusted && project.path.is_some())
        .collect()
}

pub fn agents(app: &App) -> Vec<String> {
    app.shared
        .agents
        .iter()
        .filter(|agent| agent.available && AGENTS.contains(&agent.agent.as_str()))
        .map(|agent| agent.agent.clone())
        .collect()
}

/// Accounts that work with nobody signed in.
pub fn accounts<'a>(app: &'a App, agent: &str) -> Vec<&'a Account> {
    app.shared
        .accounts
        .iter()
        .filter(|account| {
            account.agent == agent
                && (agent == "fake"
                    || (matches!(account.auth, AccountAuth::ApiKey)
                        && matches!(account.credential_status, CredentialStatus::ApiKey)))
        })
        .collect()
}

pub fn needs_account(agent: &str) -> bool {
    agent != "fake"
}

impl Draft {
    /// Everything chosen, to tell whether any of it changed.
    pub fn choices(&self) -> String {
        let words = [
            &self.prompt,
            &self.model,
            &self.every,
            &self.runs,
            &self.event,
        ];
        format!(
            "{:?}",
            (
                words.map(|edit| edit.text.trim()),
                (&self.project, &self.agent, &self.account, self.access),
                (self.kind, self.start.value(), self.repeat, &self.unit),
                self.paused,
            )
        )
    }

    /// Whether it holds words that would have to be typed again.
    pub fn typed(&self) -> bool {
        let words = [&self.prompt, &self.model, &self.event];
        self.open && words.iter().any(|edit| !edit.text.trim().is_empty())
    }

    /// The connection ended. A request on its way is in the recovery list by
    /// the time there's another.
    pub fn interrupt(&mut self) {
        self.sending = false;
        self.failure = None;
        self.start.close_picker();
        self.calendar = None;
        for menu in [
            &mut self.project_menu,
            &mut self.agent_menu,
            &mut self.account_menu,
            &mut self.model_menu,
            &mut self.unit_menu,
        ] {
            *menu = SelectState::default();
        }
    }

    pub fn choose_project(&mut self, id: &str) {
        if self.project.as_deref() != Some(id) {
            self.project = Some(id.into());
            // Access was chosen for the other project.
            self.access = Access::None;
        }
    }

    pub fn choose_agent(&mut self, agent: &str) {
        if self.agent.as_deref() != Some(agent) {
            self.agent = Some(agent.into());
            self.account = None;
            self.model = TextEdit::default();
        }
    }

    fn repeat(&self) -> Result<TaskRepeat, Box<Problems>> {
        let mut problems = Problems::default();
        let size = UNITS
            .iter()
            .find(|(id, ..)| *id == self.unit)
            .map_or(60, |(_, _, size)| *size);
        let interval = (self.every.text.trim().parse::<u64>().ok())
            .and_then(|count| count.checked_mul(size))
            .filter(|seconds| (60..=31_536_000).contains(seconds));
        if interval.is_none() {
            problems.every = Some("Enter a whole number, up to one year in total.".into());
        }
        let runs =
            (self.runs.text.trim().parse::<u64>().ok()).filter(|runs| (2..=1000).contains(runs));
        if runs.is_none() {
            problems.runs = Some("Enter a number from 2 to 1000.".into());
        }
        match (interval, runs) {
            (Some(interval_seconds), Some(max_runs)) => Ok(TaskRepeat {
                interval_seconds,
                max_runs,
            }),
            _ => Err(problems.into()),
        }
    }

    /// The trigger as the server defines it, checked against its limits.
    pub fn trigger(&self, now: u64) -> Result<TaskTrigger, Box<Problems>> {
        if self.kind == Kind::Event {
            let name = self.event.text.trim();
            let simple = name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
            if !(1..=96).contains(&name.len()) || !simple {
                return Err(Box::new(Problems {
                    event: Some(
                        "Use up to 96 letters, numbers, dots, dashes or underscores.".into(),
                    ),
                    ..Problems::default()
                }));
            }
            return Ok(TaskTrigger::Event {
                event_type: name.into(),
            });
        }
        let repeat = if self.repeat {
            self.repeat().map(Some)
        } else {
            Ok(None)
        };
        let due = match self.start.value() {
            None => Err("Enter a date and time."),
            Some(value) => match words::instant(value) {
                None => Err("Clocks skip this time that day. Choose another."),
                Some(due) if due <= now => Err("This time has passed. Choose a later one."),
                Some(due) => Ok(due),
            },
        };
        match (due, repeat) {
            (Ok(due_at), Ok(repeat)) => {
                let last =
                    (repeat.as_ref()).map_or(due_at, |repeat| words::last_due(due_at, repeat));
                if last > MAX_TIME {
                    return Err(Box::new(Problems {
                        start: Some("Choose an earlier date.".into()),
                        ..Problems::default()
                    }));
                }
                Ok(TaskTrigger::Schedule { due_at, repeat })
            }
            (due, repeat) => {
                let mut problems = repeat.err().unwrap_or_default();
                problems.start = due.err().map(Into::into);
                Err(problems)
            }
        }
    }

    /// The exact request, or everything that needs fixing first.
    pub fn input(&self, app: &App, now: u64) -> Result<CreateTask, Box<Problems>> {
        let trigger = self.trigger(now);
        let mut problems = Problems::default();
        if let Err(found) = &trigger {
            problems.start.clone_from(&found.start);
            problems.every.clone_from(&found.every);
            problems.runs.clone_from(&found.runs);
            problems.event.clone_from(&found.event);
        }
        let prompt = self.prompt.text.clone();
        if prompt.trim().is_empty() {
            problems.prompt = Some("Say what the agent should do.".into());
        } else if prompt.len() > MAX_PROMPT {
            problems.prompt = Some("This is too long. Keep it under 128 KB.".into());
        }
        let project = (self.project.as_deref())
            .filter(|id| usable_projects(app).iter().any(|p| p.project_id == *id));
        if project.is_none() {
            problems.project = Some("Choose a trusted project.".into());
        }
        let agent = self.agent.as_deref();
        if agent.is_none() {
            problems.agent = Some("Choose an agent.".into());
        }
        // A kept draft may name an account that has since gone.
        let account = (self.account.clone()).filter(|id| {
            agent.is_some_and(|a| accounts(app, a).iter().any(|a| &a.account_id == id))
        });
        if agent.is_some_and(needs_account) && account.is_none() {
            problems.account = Some("Choose an account with an API key.".into());
        }
        let model = self.model.text.trim();
        if model.len() > 128 || model.contains(char::is_whitespace) {
            problems.model = Some("Enter one model name without spaces.".into());
        } else if agent == Some("opencode")
            && !(model.starts_with("openai/") && model.len() > "openai/".len())
        {
            problems.model = Some("OpenCode tasks need a model that starts with openai/.".into());
        }
        let (Ok(trigger), Some(project), Some(agent)) = (trigger, project, agent) else {
            return Err(problems.into());
        };
        if problems != Problems::default() {
            return Err(problems.into());
        }
        Ok(CreateTask {
            request_id: fresh_id(),
            project_id: project.into(),
            agent: agent.into(),
            account_id: account,
            model: (!model.is_empty()).then(|| model.into()),
            access: self.access,
            prompt,
            trigger,
            paused: self.paused,
        })
    }
}

/// Follow the calendar while it's open. Tab leaves it for the button that
/// opened it, and another month is said.
pub fn dates(app: &mut App, tx: &mut Tx) {
    if !app.features.work.tasks.draft.start.is_picker_open() {
        app.features.work.tasks.draft.calendar = None;
        return;
    }
    let draft = &mut tasks::state(app).draft;
    let Some(picker) = draft.start.picker() else {
        return;
    };
    let (year, month) = (picker.year(), picker.month());
    let within = tx.focus_within("task-start-popover-content");
    let before = draft.calendar.replace((year, month, within));
    let Some((old_year, old_month, was)) = before else {
        return;
    };
    if was && !within && tx.focused().is_some() {
        draft.start.close_picker();
        draft.calendar = None;
        if tx.focused() != Some("task-start-picker") {
            ui::land(tx, "task-start-picker", true);
        }
    } else if (year, month) != (old_year, old_month) {
        app.say.push(words::month(year, month));
    }
}

/// An earlier create may have worked. Another could make a second task.
pub fn unconfirmed(app: &App) -> bool {
    super::unconfirmed(app, TASK_CREATE.name(), &[])
}

pub fn create(app: &mut App) {
    let draft = &app.features.work.tasks.draft;
    if draft.sending || unconfirmed(app) {
        return;
    }
    let input = draft.input(app, now_ms());
    let draft = &mut tasks::state(app).draft;
    draft.tried = true;
    let input = match input {
        Ok(input) => input,
        Err(problems) => {
            // The problem may be far above the button.
            if let Some(first) = problems.first() {
                app.focus = Some(first.into());
                app.reveal = Some(first.into());
            }
            return;
        }
    };
    draft.sending = true;
    draft.sent = Some((input.request_id.clone(), draft.choices()));
    draft.failure = None;
    let label = format!("Create the task “{}”", words::brief(&input.prompt));
    app.send(TASK_CREATE, input, None, label, |app, result| {
        let draft = &mut tasks::state(app).draft;
        draft.sending = false;
        match result {
            Ok(_) => {
                *draft = Draft::default();
                app.follow = Some(("task-new".into(), &["task-form"]));
                app.notify("Task created");
            }
            Err(failure) => {
                draft.failure = Some(failure);
                app.follow = Some(("task-create".into(), &["task-form"]));
            }
        }
        tasks::load(app);
    });
}
