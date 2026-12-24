//! Scheduled tasks and delegated agents.

mod agents;
mod agents_view;
mod draft;
mod draft_view;
mod tasks;
mod tasks_view;
#[cfg(test)]
mod tests;
mod words;

use crate::{App, Hint};
use lil_rune_core::{
    Prepared,
    protocol::methods::{SUBAGENT_START, TASK_CREATE},
};
use rune::{Cx, El};
use rune_kit::Kit;
use serde_json::Value;

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "task.configure",
    "task.create",
    "task.list",
    "task.pause",
    "task.delete",
    "task.trigger",
    "task.runs",
    "task.cancel",
    "subagent.start",
    "subagent.list",
    "subagent.wait",
    "subagent.cancel",
];

#[derive(Default)]
pub struct State {
    tasks: tasks::Tasks,
    agents: agents::Agents,
}

impl State {
    pub fn settled(&mut self, method: &str) {
        if method == TASK_CREATE.name() {
            super::clear(&mut self.tasks.draft.failure);
        }
        super::clear(&mut self.agents.problem);
        self.tasks
            .problem
            .take_if(|(_, failure)| failure.uncertain());
    }

    /// Drop everything loaded from a server. Dropping a wait aborts it.
    /// A new task and each conversation's agent prompt stay.
    pub fn forget(&mut self) {
        self.tasks.forget();
        self.agents.forget();
    }

    /// Drop what was typed for the last server.
    pub fn leave(&mut self) {
        *self = Self::default();
    }
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    tasks::refresh(app, hint);
    agents::refresh(app, hint);
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    tasks::opened(app);
    agents::sync(app);
}

/// Settings › Tasks.
pub fn section(app: &App, k: &Kit, cx: &mut Cx<App>, layer: &mut Vec<El>) -> El {
    tasks_view::section(app, k, cx, layer)
}

/// The Agents panel.
pub fn pane(app: &App, k: &Kit, cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    agents_view::pane(app, k, cx)
}

/// Typed text that only this window holds.
pub fn unsaved(app: &App) -> Vec<String> {
    let work = &app.features.work;
    let mut all = vec![];
    if work.tasks.draft.typed() {
        all.push("a new task".into());
    }
    match work.agents.typed() {
        0 => {}
        1 => all.push("instructions for a new agent".into()),
        count => all.push(format!(
            "instructions for new agents in {count} conversations"
        )),
    }
    all
}

/// Whether an earlier command with these fields may have worked. Sending a
/// fresh one could then do the work twice. Only commands that start work need
/// this: repeating a pause, stop, delete or switch changes nothing more, and
/// must stay possible.
fn unconfirmed(app: &App, method: &str, subject: &[(&str, &str)]) -> bool {
    app.unresolved.iter().any(|entry| {
        entry.item.method == method
            && serde_json::from_str::<Value>(entry.item.body())
                // Unreadable could be about anything, so it counts.
                .map_or(true, |body| {
                    subject.iter().all(|(field, id)| body[*field] == *id)
                })
    })
}

/// Follow the calendar of a new task, once the window has drawn it.
pub fn dates(app: &mut App, tx: &mut rune::Tx) {
    draft::dates(app, tx);
}

/// A retry confirmed this command, so its form has done its job. Anything
/// typed since stays.
pub fn settled(app: &mut App, item: &Prepared) {
    let Ok(input) = item.value() else { return };
    let text = |name: &str| input[name].as_str().unwrap_or_default();
    let work = &mut app.features.work;
    if item.method == SUBAGENT_START.name() {
        work.agents.sent(text("parentThreadId"), text("prompt"));
    } else if item.method == TASK_CREATE.name() {
        let draft = &mut work.tasks.draft;
        // A late answer can be about an earlier task.
        let sent = draft.sent.take_if(|(id, _)| *id == item.request_id);
        let Some((_, choices)) = sent else { return };
        if choices == draft.choices() {
            *draft = draft::Draft::default();
        } else if draft.open {
            app.notify("The task was created as it was when you chose Create. Your later changes are still in the form and aren’t part of it.");
        }
    }
}
