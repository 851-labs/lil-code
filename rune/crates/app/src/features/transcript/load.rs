//! Reads for the open conversation. Each runs one at a time and ignores
//! replies about a conversation that's no longer open.

use super::{State, activity::Recorded, ask, chat::Chat};
use crate::App;
use lil_rune_core::{
    Failure,
    model::{Activity, Interaction, Snapshot},
    protocol::{
        InteractionQuery, ThreadQuery,
        methods::{INTERACTION_READ, THREAD_READ},
    },
};

/// Turns per page.
const PAGE: usize = 20;

fn state(app: &mut App) -> &mut State {
    &mut app.features.transcript
}

/// The open conversation and the project that authorizes reading it.
fn subject(app: &App) -> Option<(String, Option<String>)> {
    let state = &app.features.transcript;
    let id = state.thread_id.clone()?;
    let project = match &state.chat {
        Some(chat) => chat.thread.project_id.clone(),
        None => app.thread().and_then(|thread| thread.project_id.clone()),
    };
    Some((id, project))
}

/// Reload the newest page and the latest turn's activity together.
pub fn newest(app: &mut App) {
    let Some((id, project)) = subject(app) else {
        return;
    };
    if let Some(ticket) = state(app).newest.begin() {
        let input = ThreadQuery {
            thread_id: id.clone(),
            before: None,
            limit: Some(PAGE),
        };
        app.load(THREAD_READ, input, project.as_deref(), move |app, page| {
            let Some(again) = state(app).newest.finish(ticket) else {
                return;
            };
            show(app, page);
            if again {
                newest(app);
            }
        });
    }
    latest_activity(app, id, project);
}

fn show(app: &mut App, page: Result<Snapshot, Failure>) {
    let state = state(app);
    match page {
        Ok(page) => {
            state.failure = None;
            let fresh = match &mut state.chat {
                Some(chat) => chat.refresh(page),
                None => {
                    state.chat = Some(Chat::new(page));
                    true
                }
            };
            if !fresh {
                return;
            }
        }
        Err(failure) => {
            // What's already here stays readable.
            state.failure = Some(failure);
            return;
        }
    }
    state.arrange();
    ask::prepare(state);
    past_activity(app);
    ask::check_owner(app);
}

/// Add the page before the oldest message. Returns whether a read started.
pub fn older(app: &mut App) -> bool {
    let Some((id, project)) = subject(app) else {
        return false;
    };
    let state = state(app);
    let Some(before) = state.chat.as_ref().and_then(|chat| chat.before) else {
        return false;
    };
    if state.older.busy() {
        return false;
    }
    let Some(ticket) = state.older.begin() else {
        return false;
    };
    state.older_failure = None;
    let input = ThreadQuery {
        thread_id: id,
        before: Some(before),
        limit: Some(PAGE),
    };
    app.load(
        THREAD_READ,
        input,
        project.as_deref(),
        move |app, page: Result<Snapshot, _>| {
            let state = &mut app.features.transcript;
            if state.older.finish(ticket).is_none() {
                return;
            }
            match page {
                Ok(page) => {
                    if let Some(chat) = &mut state.chat {
                        chat.prepend(before, page);
                    }
                    state.arrange();
                    if std::mem::take(&mut state.asked_older) {
                        app.say.push("Earlier messages loaded.".into());
                    }
                    past_activity(app);
                }
                Err(failure) => state.older_failure = Some(failure),
            }
        },
    );
    true
}

fn latest_activity(app: &mut App, id: String, project: Option<String>) {
    let Some(ticket) = state(app).latest_activity.begin() else {
        return;
    };
    let input = InteractionQuery {
        thread_id: id.clone(),
        turn_id: None,
    };
    app.load(
        INTERACTION_READ,
        input,
        project.as_deref(),
        move |app, reply: Result<Interaction, _>| {
            let Some(again) = state(app).latest_activity.finish(ticket) else {
                return;
            };
            match reply {
                Ok(reply) => record(state(app), reply),
                Err(failure) => {
                    let state = state(app);
                    if let Some(turn) = state.chat.as_ref().map(|c| c.thread.turn_id.clone()) {
                        state.activity.entry(turn).or_default().failure = Some(failure);
                        state.arrange();
                    }
                }
            }
            if again {
                let project = subject(app).and_then(|(_, project)| project);
                latest_activity(app, id, project);
            } else {
                past_activity(app);
            }
        },
    );
}

/// Each read replaces a turn's events. An older one never does.
fn record(state: &mut State, reply: Interaction) {
    if state.thread_id.as_ref() != Some(&reply.thread_id) {
        return;
    }
    let recorded = state.activity.entry(reply.turn_id.clone()).or_default();
    if recorded.seq > reply.seq {
        return;
    }
    *recorded = Recorded::new(reply);
    if let Some(question) = recorded.question().cloned() {
        ask::follow(state, &question);
    }
    state.arrange();
}

/// Read what earlier turns did, one turn at a time, newest first. A finished
/// turn never changes, so once is enough.
pub fn past_activity(app: &mut App) {
    let Some((id, project)) = subject(app) else {
        return;
    };
    let state = state(app);
    let Some(chat) = &state.chat else { return };
    let missing = chat.turns.iter().rev().find(|turn| {
        turn.status.activity() == Activity::Finished
            && match (
                state.activity.get(&turn.turn_id),
                chat.settled.get(&turn.turn_id),
            ) {
                (Some(recorded), Some(settled)) => {
                    recorded.failure.is_none() && recorded.seq < *settled
                }
                _ => true,
            }
    });
    let Some(turn_id) = missing.map(|turn| turn.turn_id.clone()) else {
        return;
    };
    if state.past_activity.busy() {
        return;
    }
    let Some(ticket) = state.past_activity.begin() else {
        return;
    };
    let input = InteractionQuery {
        thread_id: id,
        turn_id: Some(turn_id.clone()),
    };
    app.load(
        INTERACTION_READ,
        input,
        project.as_deref(),
        move |app, reply: Result<Interaction, _>| {
            let state = &mut app.features.transcript;
            if state.past_activity.finish(ticket).is_none() {
                return;
            }
            match reply {
                Ok(reply) => record(state, reply),
                Err(failure) => {
                    // Shown with a way to try again, rather than retried here.
                    state.activity.entry(turn_id).or_default().failure = Some(failure);
                    state.arrange();
                }
            }
            past_activity(app);
        },
    );
}
