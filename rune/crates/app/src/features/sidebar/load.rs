//! Reading the three lists. They're applied together, so a row doesn't jump
//! between places while the later replies arrive.

use super::{arrange, reveal, sent};
use crate::App;
use lil_rune_core::{
    Failure, Gate,
    model::{Kept, Open, Thread},
    protocol::{
        Empty, Grouping, ProjectView, Section, Sidebar, Status, ThreadsQuery,
        methods::{PROJECT_LIST, SIDEBAR_READ, THREAD_LIST},
    },
};
use serde::Deserialize;
use std::time::Duration;

/// Streaming work sends many hints. After a reload that was asked for again,
/// wait this long, so a busy server costs a few reads a second at most.
const PAUSE: Duration = Duration::from_millis(120);

/// Each row is decoded on its own, so one this build can't read doesn't hide
/// the rest.
#[derive(Deserialize)]
pub struct Threads {
    threads: Vec<Kept<Thread>>,
}

#[derive(Deserialize)]
struct Projects {
    projects: Vec<Kept<ProjectView>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Organization {
    group_by: Open<Grouping>,
    pinned_thread_ids: Vec<String>,
    sections: Vec<Kept<Section>>,
}

type Reply<T> = Option<Result<T, Failure>>;

#[derive(Default)]
pub struct Loads {
    gate: Gate,
    /// A follow-up read is already on its way.
    pausing: bool,
    waiting: usize,
    threads: Reply<Threads>,
    projects: Reply<Projects>,
    sidebar: Reply<Organization>,

    /// The conversation list arrived at least once.
    pub ready: bool,
    /// Why the last conversation read failed. What was loaded before stays.
    pub failure: Option<Failure>,
    pub projects_ready: bool,
    /// They were read since the live updates began, so no change was missed.
    pub projects_fresh: bool,
    /// The same goes for the read in flight.
    pub current: bool,
    pub projects_failure: Option<Failure>,
    pub sidebar_failure: Option<Failure>,
    /// Conversations, projects and sections this build can't read.
    pub unreadable: usize,
    pub unreadable_projects: usize,
    pub unreadable_sections: usize,
    /// A grouping this build doesn't know. Rows are shown ungrouped.
    pub grouping: Option<String>,
}

/// Read everything again, now or right after the read in flight.
pub fn reload(app: &mut App) {
    let Some(api) = app.api.clone() else { return };
    let loads = &mut app.features.sidebar.loads;
    if loads.pausing {
        return;
    }
    let Some(ticket) = loads.gate.begin() else {
        return;
    };
    loads.current = true;
    // Pins and sections cover every conversation, so a filtered reader is
    // refused. It gets a plain list instead of an error.
    let organized = api.unfiltered() && api.allows(SIDEBAR_READ, None);
    loads.waiting = 2 + usize::from(organized);
    let query = ThreadsQuery {
        project_id: None,
        include_archived: true,
    };
    app.load(THREAD_LIST, query, None, move |app, reply| {
        app.features.sidebar.loads.threads = Some(reply);
        arrived(app, ticket);
    });
    app.load(PROJECT_LIST, Empty {}, None, move |app, reply| {
        app.features.sidebar.loads.projects = Some(reply);
        arrived(app, ticket);
    });
    if organized {
        app.load(SIDEBAR_READ, Empty {}, None, move |app, reply| {
            app.features.sidebar.loads.sidebar = Some(reply);
            arrived(app, ticket);
        });
    } else {
        app.shared.sidebar = None;
    }
}

fn arrived(app: &mut App, ticket: u64) {
    let loads = &mut app.features.sidebar.loads;
    loads.waiting = loads.waiting.saturating_sub(1);
    if loads.waiting > 0 {
        return;
    }
    let Some(again) = loads.gate.finish(ticket) else {
        return;
    };
    // Only lists that all arrived, with nothing newer to read, can tell
    // whether a lost request took effect.
    let whole = !again
        && matches!(loads.threads, Some(Ok(_)))
        && matches!(loads.projects, Some(Ok(_)))
        && !matches!(loads.sidebar, Some(Err(_)));
    match loads.threads.take() {
        Some(Ok(reply)) => show(app, reply),
        Some(Err(failure)) => loads.failure = Some(failure),
        None => {}
    }
    let loads = &mut app.features.sidebar.loads;
    match loads.projects.take() {
        Some(Ok(reply)) => {
            let before = reply.projects.len();
            app.shared.projects = known(reply.projects);
            loads.unreadable_projects = before - app.shared.projects.len();
            loads.projects_ready = true;
            loads.projects_fresh |= loads.current;
            loads.projects_failure = None;
            crate::features::terminal::reconsider(app);
        }
        Some(Err(failure)) => loads.projects_failure = Some(failure),
        None => {}
    }
    let loads = &mut app.features.sidebar.loads;
    match loads.sidebar.take() {
        Some(Ok(reply)) => {
            let before = reply.sections.len();
            let sections = known(reply.sections);
            loads.unreadable_sections = before - sections.len();
            loads.grouping = match &reply.group_by {
                Open::Known(_) => None,
                Open::Unknown(name) => Some(name.clone()),
            };
            app.shared.sidebar = Some(Sidebar {
                group_by: reply.group_by.known().unwrap_or(Grouping::None),
                pinned_thread_ids: reply.pinned_thread_ids,
                sections,
            });
            loads.sidebar_failure = None;
        }
        Some(Err(failure)) => {
            if matches!(&failure, Failure::Rejected { status: 403, .. }) {
                app.shared.sidebar = None;
            }
            loads.sidebar_failure = Some(failure);
        }
        None => {}
    }
    let first = app.features.sidebar.version == 0;
    arrange(app);
    if first {
        reveal(app);
    }
    if whole {
        sent::check(app);
    }
    if again {
        app.features.sidebar.loads.pausing = true;
        // Built inside the task, because a timer needs the runtime.
        app.link
            .run(async { tokio::time::sleep(PAUSE).await }, |app, ()| {
                app.features.sidebar.loads.pausing = false;
                reload(app);
            });
    }
}

/// Take in a new conversation list, counting what this build can't read.
pub fn show(app: &mut App, reply: Threads) {
    let loads = &mut app.features.sidebar.loads;
    let before = reply.threads.len();
    let known = known(reply.threads);
    let first = !std::mem::replace(&mut loads.ready, true);
    loads.unreadable = before - known.len();
    loads.failure = None;
    let old = std::mem::replace(&mut app.shared.threads, known);
    if first {
        return;
    }
    // A request expires in minutes, so say so wherever the person is.
    let waits = |thread: &Thread| thread.status == Open::Known(Status::Waiting);
    let open = app.thread_id();
    let news: Vec<String> = (app.shared.threads.iter())
        .filter(|now| waits(now) && open != Some(now.thread_id.as_str()))
        .filter(|now| !old.iter().any(|t| t.thread_id == now.thread_id && waits(t)))
        .map(|now| format!("“{}” is waiting for you", crate::ui::visible(&now.title)))
        .collect();
    for words in news {
        app.notify(words);
    }
}

fn known<T>(rows: Vec<Kept<T>>) -> Vec<T> {
    rows.into_iter()
        .filter_map(|row| match row {
            Kept::Known(row) => Some(row),
            Kept::Unknown(_) => None,
        })
        .collect()
}
