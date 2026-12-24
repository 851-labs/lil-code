//! Delegated agents of the open conversation. The server keeps the live list
//! only on the device that runs the parent.

use super::words;
use crate::{App, Hint, Pane, ui::visible};
use lil_rune_core::{
    Failure, Gate, fresh_id,
    model::{Kept, Open, Thread},
    protocol::{
        CancelSubagent, ListSubagents, StartSubagent, Status, WaitSubagents,
        methods::{SUBAGENT_CANCEL, SUBAGENT_LIST, SUBAGENT_START, SUBAGENT_WAIT},
    },
};
use rune::TextEdit;
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use tokio::task::AbortHandle;

/// The longest wait the server accepts.
const WAIT_MS: u64 = 30_000;
/// An unfinished reply sooner than this isn't a timeout. Asking again right
/// away could spin, so leave it to the next change hint.
const TOO_SOON: Duration = Duration::from_secs(1);

#[derive(Clone, Deserialize)]
pub struct Children {
    pub limit: usize,
    pub complete: bool,
    pub children: Vec<Child>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Child {
    pub thread_id: String,
    pub turn_id: String,
    pub status: Open<Status>,
    pub error: Option<String>,
    pub result: Option<String>,
    pub truncated: bool,
}

/// The parent turn on screen.
#[derive(Clone, PartialEq, Eq)]
pub struct Subject {
    pub thread_id: String,
    pub turn_id: String,
    project: Option<String>,
}

impl Subject {
    fn query(&self) -> ListSubagents {
        ListSubagents {
            parent_thread_id: self.thread_id.clone(),
            parent_turn_id: self.turn_id.clone(),
        }
    }
}

/// A wait on the server. Dropping it closes the request.
struct Waiting(AbortHandle);

impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.abort();
    }
}

#[derive(Default)]
pub struct Agents {
    subject: Option<Subject>,
    gate: Gate,
    pub list: Option<Children>,
    pub failure: Option<Failure>,
    wait_gate: Gate,
    waiting: Option<Waiting>,
    /// Counts applied lists, so a wait can tell whether it's older than one.
    applied: u64,
    /// What's typed for a new agent, by the conversation it was typed in.
    prompts: HashMap<String, TextEdit>,
    /// Conversations with a start on its way.
    pub sending: HashSet<String>,
    /// Child threads being stopped.
    pub stopping: HashSet<String>,
    /// The last failed start or stop.
    pub problem: Option<Failure>,
    /// Focus went to the last child when the form went away. Until every result
    /// is in, one can push it out of sight.
    pub landed: bool,
    /// Children whose whole result is shown.
    pub expanded: HashSet<String>,
}

impl Agents {
    pub fn settled(&mut self) {
        crate::features::clear(&mut self.problem);
    }

    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// Drop what the server sent. Typed prompts stay with their conversations.
    pub fn forget(&mut self) {
        *self = Self {
            prompts: std::mem::take(&mut self.prompts),
            ..Self::default()
        };
    }

    pub fn prompt(&self, thread_id: &str) -> Option<&TextEdit> {
        self.prompts.get(thread_id)
    }

    /// Whether anything is typed for a new agent in this conversation.
    pub fn has_words(&self, thread_id: &str) -> bool {
        (self.prompt(thread_id)).is_some_and(|edit| !edit.text.trim().is_empty())
    }

    /// The agent started with this prompt. Keep anything typed since.
    pub fn sent(&mut self, thread_id: &str, prompt: &str) {
        if let Some(edit) = self.prompts.get_mut(thread_id)
            && edit.text == prompt
        {
            edit.replace_text("");
        }
    }

    /// How many conversations hold a typed prompt.
    pub fn typed(&self) -> usize {
        self.prompts.keys().filter(|id| self.has_words(id)).count()
    }

    fn stop_waiting(&mut self) {
        self.waiting = None;
        self.wait_gate.reset();
    }
}

pub fn state(app: &mut App) -> &mut Agents {
    &mut app.features.work.agents
}

pub fn prompt_mut<'a>(app: &'a mut App, thread_id: &str) -> &'a mut TextEdit {
    let prompts = &mut state(app).prompts;
    prompts.entry(thread_id.to_owned()).or_default()
}

/// A thread's link to the turn that started it, known or not.
pub fn parent(thread: &Thread) -> Option<&Kept<ListSubagents>> {
    thread.parent.as_ref()
}

/// Only an ordinary conversation on its own device has a live list.
fn subject(app: &App) -> Option<Subject> {
    if !app.pane_visible(Pane::Agents) {
        return None;
    }
    let thread = app.thread()?;
    let project = thread.project_id.as_deref();
    (parent(thread).is_none() && app.owns(thread) && app.allows(SUBAGENT_LIST, project)).then(
        || Subject {
            thread_id: thread.thread_id.clone(),
            turn_id: thread.turn_id.clone(),
            project: thread.project_id.clone(),
        },
    )
}

/// Follow what's on screen. Safe to call at any time.
pub fn sync(app: &mut App) {
    let next = subject(app);
    let agents = state(app);
    if agents.subject == next {
        return;
    }
    let same_thread = match (&agents.subject, &next) {
        (Some(old), Some(new)) => old.thread_id == new.thread_id,
        _ => false,
    };
    agents.stop_waiting();
    agents.gate.reset();
    agents.list = None;
    agents.failure = None;
    if next.is_some() && !same_thread {
        agents.problem = None;
        agents.expanded.clear();
    }
    agents.subject = next;
    load(app);
}

pub fn refresh(app: &mut App, hint: &Hint) {
    sync(app);
    let project = state(app).subject.as_ref().map(|s| s.project.clone());
    if let Some(project) = project
        && hint.touches(project.as_deref())
    {
        load(app);
    }
}

pub fn load(app: &mut App) {
    let Some(subject) = state(app).subject.clone() else {
        return;
    };
    let Some(ticket) = state(app).gate.begin() else {
        return;
    };
    let project = subject.project.clone();
    app.load(
        SUBAGENT_LIST,
        subject.query(),
        project.as_deref(),
        move |app, result: Result<Children, _>| {
            let agents = state(app);
            let Some(again) = agents.gate.finish(ticket) else {
                return;
            };
            match result {
                Ok(list) => {
                    agents.failure = None;
                    let running = list.children.iter().any(|child| child.result.is_none());
                    // Any agent's result can come after focus went there, and
                    // pushes it away.
                    let landed = agents.landed;
                    agents.landed = landed && running;
                    agents.list = Some(list);
                    agents.applied += 1;
                    if landed {
                        app.keep = Some("agents-scroll");
                    }
                    make_way(app);
                }
                Err(failure) => {
                    agents.stop_waiting();
                    agents.failure = Some(failure);
                    if !again {
                        return;
                    }
                }
            }
            if again {
                load(app);
            } else {
                follow(app);
            }
        },
    );
}

/// The form for another agent goes away once there's no room for one and no
/// words in it. Focus goes on with the newest agent.
fn make_way(app: &mut App) {
    let full = app
        .thread()
        .is_some_and(|thread| blocked(app, thread).is_some());
    let id = app.thread_id().unwrap_or_default();
    let agents = &app.features.work.agents;
    let children = agents.list.iter().flat_map(|list| &list.children);
    let running = children.clone().any(|child| child.result.is_none());
    if let Some(last) = children.last().filter(|_| full && !agents.has_words(id)) {
        let open = format!("agent-open-{}", last.thread_id);
        app.leave.push((open, vec!["agents-start".into()]));
        state(app).landed = running;
    }
}

/// Hold one bounded wait while something is running and on screen.
fn follow(app: &mut App) {
    if subject(app) != state(app).subject {
        return sync(app);
    }
    let agents = state(app);
    let Some(subject) = agents.subject.clone() else {
        return;
    };
    if agents.waiting.is_some() || agents.list.as_ref().is_none_or(|list| list.complete) {
        return;
    }
    let Some(ticket) = agents.wait_gate.begin() else {
        return;
    };
    let (seen, began) = (agents.applied, Instant::now());
    let project = subject.project.clone();
    let input = WaitSubagents {
        parent_thread_id: subject.thread_id,
        parent_turn_id: subject.turn_id,
        timeout_ms: Some(WAIT_MS),
    };
    let handle = app.load_abortable(
        SUBAGENT_WAIT,
        input,
        project.as_deref(),
        move |app, result: Result<Children, _>| {
            let agents = state(app);
            if agents.wait_gate.finish(ticket).is_none() {
                return;
            }
            agents.waiting = None;
            match result {
                Ok(list) => {
                    let quick = !list.complete && began.elapsed() < TOO_SOON;
                    if agents.applied == seen {
                        agents.list = Some(list);
                        make_way(app);
                        if !quick {
                            follow(app);
                        }
                    } else if !quick {
                        // A list read during the wait may be newer.
                        load(app);
                    }
                }
                Err(failure) => agents.failure = Some(failure),
            }
        },
    );
    state(app).waiting = handle.map(Waiting);
}

/// Why another agent can't be started now, in words. `None` when it can.
pub fn blocked(app: &App, thread: &Thread) -> Option<String> {
    let project = thread.project_id.as_deref();
    if !app.allows(SUBAGENT_START, project) {
        return Some("This connection can’t start agents.".into());
    }
    match &thread.status {
        Open::Known(Status::Running) => {}
        Open::Known(Status::Waiting) => {
            return Some("Answer the open question or approval in this conversation first.".into());
        }
        Open::Known(_) => {
            return Some("You can start an agent while this conversation is working.".into());
        }
        Open::Unknown(name) => {
            return Some(format!(
                "This conversation has a status this app doesn’t know ({}).",
                visible(name)
            ));
        }
    }
    let list = app.features.work.agents.list.as_ref()?;
    (list.children.len() >= list.limit).then(|| {
        format!(
            "This turn has started all {} agents it can. Finished ones count too.",
            list.limit
        )
    })
}

/// An earlier start from this conversation may have worked.
pub fn unconfirmed(app: &App, thread_id: &str) -> bool {
    let subject = [("parentThreadId", thread_id)];
    super::unconfirmed(app, SUBAGENT_START.name(), &subject)
}

pub fn start(app: &mut App) {
    let Some(thread) = app.thread().cloned() else {
        return;
    };
    let agents = &app.features.work.agents;
    let Some(prompt) = agents.prompt(&thread.thread_id).map(|e| e.text.clone()) else {
        return;
    };
    if prompt.trim().is_empty()
        || agents.list.is_none()
        || blocked(app, &thread).is_some()
        || unconfirmed(app, &thread.thread_id)
    {
        return;
    }
    let agents = state(app);
    if !agents.sending.insert(thread.thread_id.clone()) {
        return;
    }
    agents.problem = None;
    let label = format!("Start an agent on “{}”", words::brief(&prompt));
    let input = StartSubagent {
        request_id: fresh_id(),
        parent_thread_id: thread.thread_id.clone(),
        parent_turn_id: thread.turn_id,
        agent: thread.agent,
        prompt: prompt.clone(),
    };
    let project = thread.project_id;
    app.send(
        SUBAGENT_START,
        input,
        project.as_deref(),
        label,
        move |app, result| {
            let here = app.thread_id() == Some(&thread.thread_id);
            let agents = state(app);
            agents.sending.remove(&thread.thread_id);
            match result {
                Ok(_) => {
                    // Keep anything typed since.
                    agents.sent(&thread.thread_id, &prompt);
                    if here {
                        make_way(app);
                    }
                }
                Err(failure) if here => agents.problem = Some(failure),
                Err(failure) => app.missed("The agent didn’t start", &failure),
            }
            load(app);
        },
    );
}

/// Stop one child of any turn of the open conversation.
pub fn stop(app: &mut App, link: &ListSubagents, thread_id: &str, turn_id: &str) {
    let agents = state(app);
    if !agents.stopping.insert(thread_id.into()) {
        return;
    }
    agents.problem = None;
    let project = app.thread().and_then(|thread| thread.project_id.clone());
    let input = CancelSubagent {
        request_id: fresh_id(),
        parent_thread_id: link.parent_thread_id.clone(),
        parent_turn_id: link.parent_turn_id.clone(),
        thread_id: thread_id.into(),
        turn_id: turn_id.into(),
    };
    let (parent, child) = (link.parent_thread_id.clone(), thread_id.to_owned());
    app.send(
        SUBAGENT_CANCEL,
        input,
        project.as_deref(),
        "Stop a delegated agent",
        move |app, result| {
            let here = app.thread_id() == Some(&parent);
            let agents = state(app);
            agents.stopping.remove(&child);
            match result {
                Ok(_) => {
                    app.pass(format!("agent-stop-{child}"), format!("agent-open-{child}"));
                }
                Err(failure) if here => agents.problem = Some(failure),
                Err(failure) => app.missed("The agent didn’t stop", &failure),
            }
            load(app);
        },
    );
}
