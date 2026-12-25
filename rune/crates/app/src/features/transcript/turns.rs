//! How a turn stands, and what can be done with it: stop, retry, fork, rewind.

use super::{State, WIDTH, ask, chat::Chat, load};
use crate::ui::Off as _;
use crate::{
    App,
    app::Confirm,
    features::composer::{self, Place},
    ui,
};
use lil_rune_core::{
    Failure, Prepared, fresh_id,
    model::{Activity, Kept, Open, Turn},
    protocol::{
        Ack, BranchKind, Cancel, ForkThread, HistoryReceipt, RetryTurn, RewindThread,
        SessionSource, Status,
        methods::{THREAD_FORK, THREAD_REWIND, TURN_CANCEL, TURN_RETRY},
    },
};
use rune::{El, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, CopyButton, Kit, Spinner, glyphs};
use serde::Deserialize;
use serde_json::Value;

pub fn agent(name: &str) -> String {
    match name {
        "codex" => "Codex".into(),
        "claude" => "Claude".into(),
        "opencode" => "OpenCode".into(),
        "fake" => "Test agent".into(),
        "" => "The agent".into(),
        other => {
            let mut letters = other.chars();
            let first = letters.next().map(|c| c.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        }
    }
}

/// Devices have no names of their own, so use enough of the ID to match the
/// device list.
pub fn device(id: &str) -> String {
    format!("Device {}", id.chars().take(8).collect::<String>())
}

/// A small text button that stays out of the way.
pub fn quiet(
    k: &Kit,
    key: &str,
    label: &str,
    enabled: bool,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    quiet_about(k, key, label, enabled, "", press)
}

/// The same, saying which of several alike it is.
fn quiet_about(
    k: &Kit,
    key: &str,
    label: &str,
    enabled: bool,
    about: &str,
    press: impl Fn(&mut App, &mut Tx) + 'static,
) -> El {
    row().key(format!("{key}-place")).child(
        Button::new(label.to_owned())
            .off(k, ButtonVariant::GhostMuted, !enabled)
            .control_size(ControlSize::Regular)
            .on_press(press)
            .build(k)
            .description(about.to_owned())
            .key(key.to_owned()),
    )
}

// Where the conversation came from

pub fn heading(app: &App, chat: &Chat, k: &Kit) -> Option<El> {
    let thread = &chat.thread;
    let mut notes: Vec<(String, Option<(&str, String)>)> = vec![];
    match &thread.origin {
        Some(Kept::Known(origin)) => {
            let words = match origin.operation {
                BranchKind::Retry => "Retried from an earlier conversation.",
                BranchKind::Fork => "Forked from an earlier conversation.",
                BranchKind::Rewind => "Rewound from an earlier conversation.",
            };
            let files = if origin.files_restored {
                ""
            } else {
                " Files weren’t restored."
            };
            notes.push((
                format!("{words}{files}"),
                Some(("Open original", origin.source_thread_id.clone())),
            ));
        }
        Some(Kept::Unknown(_)) => notes.push((
            "Made from another conversation in a way this version doesn’t recognize.".into(),
            None,
        )),
        None => {}
    }
    match &thread.imported {
        Some(Kept::Known(origin)) => {
            let source = match origin.source {
                SessionSource::Codex => "Codex",
                SessionSource::Claude => "Claude",
            };
            notes.push((
                format!("Imported from {source}. You can read it but not continue it."),
                None,
            ));
        }
        Some(Kept::Unknown(_)) => notes.push(("Imported. You can read it here.".into(), None)),
        None => {}
    }
    match &thread.parent {
        Some(Kept::Known(parent)) => notes.push((
            "Started by an agent in another conversation.".into(),
            Some(("Open parent", parent.parent_thread_id.clone())),
        )),
        Some(Kept::Unknown(_)) => notes.push(("Started by another conversation.".into(), None)),
        None => {}
    }
    if thread.archived {
        notes.push(("Archived.".into(), None));
    }
    if !app.owns(thread) {
        notes.push((format!("Runs on {}.", device(&thread.owner_id)), None));
    }
    if notes.is_empty() {
        return None;
    }
    let lines = notes.into_iter().enumerate().map(|(i, (words, link))| {
        let mut line = row().w_full().gap(8.0).items_center().min_h(24.0).child(
            text(words)
                .font(k.ty.small)
                .color(k.c.text_muted)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        );
        if let Some((label, id)) = link {
            line = line.child(quiet(
                k,
                &format!("lineage-{i}"),
                label,
                true,
                move |app, _| app.visit(id.clone()),
            ));
        }
        line
    });
    Some(
        row()
            .key("lineage")
            .w_full()
            .justify_center()
            .px(24.0)
            .py(6.0)
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_weak)
            .child(col().w_full().max_w(WIDTH).children(lines)),
    )
}

/// The point where this conversation left the original.
pub fn branch(chat: &Chat, k: &Kit) -> El {
    let words = match chat.origin().map(|origin| origin.operation) {
        Some(BranchKind::Retry) => "Retried from here",
        Some(BranchKind::Rewind) => "Rewound to here",
        _ => "Forked here",
    };
    let line = || {
        col()
            .h(1.0)
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .fill(k.c.border_weak)
    };
    row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(line())
        .child(text(words).font(k.ty.small).color(k.c.text_muted))
        .child(line())
}

pub fn earlier(state: &State, k: &Kit) -> El {
    let busy = state.older.busy();
    let mut body = col().w_full().gap(8.0).items_center();
    if let Some(failure) = &state.older_failure {
        body = body.child(ui::failure(k, failure));
    }
    body.child(ui::button(
        k,
        "transcript-earlier",
        if busy {
            "Loading earlier messages"
        } else {
            "Load earlier messages"
        },
        ButtonVariant::Ghost,
        !busy,
        |app, _| {
            app.features.transcript.asked_older = load::older(app);
        },
    ))
}

// The current turn

/// What's happening now, docked so it stays visible while reading back.
pub fn bar(app: &App, chat: &Chat, k: &Kit) -> Option<El> {
    let state = &app.features.transcript;
    let thread = &chat.thread;
    if thread.status.activity() == Activity::Finished {
        return None;
    }
    let name = agent(&thread.agent);
    let recorded = state.activity.get(&thread.turn_id);
    let asked = !chat.pending.is_empty()
        || recorded.is_some_and(|recorded| recorded.pending.is_some())
        || !app.owns(thread);
    let words = match &thread.status {
        Open::Known(Status::Running) => match recorded.and_then(|recorded| recorded.current()) {
            Some(doing) => format!("{name} is working. {doing}"),
            None => format!("{name} is working"),
        },
        Open::Known(Status::Waiting) if asked => format!("{name} is waiting for an answer"),
        Open::Known(Status::Waiting) => format!("{name} is waiting"),
        Open::Known(Status::Stopping) => "Stopping".into(),
        Open::Known(_) => return None,
        Open::Unknown(status) => {
            format!(
                "Unknown status ({status}). It may still be running. Update the app to act on it."
            )
        }
    };
    let moving = matches!(
        thread.status,
        Open::Known(Status::Running | Status::Stopping)
    );
    let mark = if moving {
        Spinner::new().size(14.0).build(k)
    } else {
        icon(&glyphs::CLOCK, 14.0).color(k.c.icon_muted)
    };
    let mut line = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .min_h(32.0)
        .child(row().a11y_hidden().child(mark))
        .child(
            text(words)
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .role("status")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere(),
        );
    let stoppable = matches!(
        thread.status,
        Open::Known(Status::Running | Status::Waiting)
    );
    if stoppable && app.owns(thread) {
        let key = format!("stop-{}", thread.turn_id);
        let enabled = app.allows(TURN_CANCEL, thread.project_id.as_deref())
            && !state.sending.contains(&key)
            && !ask::unconfirmed(app, &key);
        line = line.child(ui::button(
            k,
            "transcript-stop",
            "Stop",
            ButtonVariant::Neutral,
            enabled,
            |app, _| {
                app.pass("transcript-status", "composer-text");
                stop(app);
            },
        ));
    }
    let mut body = col().w_full().max_w(WIDTH).gap(6.0);
    if let Some(failure) = state.refused.get(&format!("stop-{}", thread.turn_id)) {
        body = body.child(ui::failure(k, failure));
    }
    Some(
        row()
            .key("transcript-status")
            .w_full()
            .justify_center()
            .px(24.0)
            .py(6.0)
            .child(body.child(line)),
    )
}

fn stop(app: &mut App) {
    let Some(chat) = &app.features.transcript.chat else {
        return;
    };
    let thread = &chat.thread;
    let (project, key) = (
        thread.project_id.clone(),
        format!("stop-{}", thread.turn_id),
    );
    let input = Cancel {
        request_id: fresh_id(),
        thread_id: thread.thread_id.clone(),
        turn_id: thread.turn_id.clone(),
    };
    ask::begin(app, &key, &input.request_id);
    let from = app.features.transcript.thread_id.clone();
    app.send(
        TURN_CANCEL,
        input,
        project.as_deref(),
        "Stop the agent",
        move |app, reply: Result<Ack, Failure>| {
            let state = &mut app.features.transcript;
            state.sending.remove(&key);
            match reply {
                Err(failure) if state.thread_id != from => {
                    if !failure.is("stale_turn") {
                        app.missed("Stop the agent", &failure);
                    }
                    return;
                }
                Err(failure) if failure.is("stale_turn") => {
                    state.news = Some("That turn had already ended.");
                }
                Err(failure) => {
                    state.refused.insert(key, failure);
                }
                Ok(_) => {}
            }
            load::newest(app);
        },
    );
}

// Finished turns

pub fn end(app: &App, chat: &Chat, turn_id: &str, k: &Kit) -> El {
    let Some(turn) = chat.turn(turn_id) else {
        return col();
    };
    let state = &app.features.transcript;
    let latest = chat.thread.turn_id == turn_id;
    let mut body = col().w_full().gap(8.0).children(outcome(chat, turn, k));
    for kind in [Branching::Retry, Branching::Fork, Branching::Rewind] {
        if let Some(failure) = state.refused.get(&kind.key(turn_id)) {
            body = body.child(ui::failure(k, failure));
        }
    }
    let mut actions = row().w_full().gap(4.0).items_center().flex_wrap();
    let asked = chat
        .items
        .iter()
        .find(|i| i.turn_id == turn_id && i.role == "user");
    let about: String = asked.map_or(String::new(), |item| {
        let words = ui::visible(item.text.trim());
        format!("For “{}”", words.chars().take(80).collect::<String>())
    });
    let answer = chat.answer(turn_id);
    if !answer.is_empty() {
        actions = actions.child(
            CopyButton::new(answer)
                .label("Copy answer")
                .build(k)
                .description(about.clone())
                .key(format!("copy-{turn_id}")),
        );
    }
    if branchable(app, chat, turn) {
        let more = format!("actions-{turn_id}");
        let first = Branching::Retry.key(turn_id);
        if latest || state.open.contains(&more) {
            for kind in [Branching::Retry, Branching::Fork, Branching::Rewind] {
                actions = actions.child(offer(app, chat, turn_id, kind, &about, k));
            }
        } else {
            actions = actions.child(quiet_about(
                k,
                &format!("more-{turn_id}"),
                "More",
                true,
                &about,
                move |app, _| {
                    app.focus = Some(first.clone());
                    app.features.transcript.toggle(&more);
                },
            ));
        }
    }
    body.child(actions.key("actions"))
}

/// Say how a turn ended unless it simply finished.
fn outcome(chat: &Chat, turn: &Turn, k: &Kit) -> Option<El> {
    let status = match &turn.status {
        Open::Known(status) => status,
        // The docked status already says so for the current turn.
        Open::Unknown(_) if chat.thread.turn_id == turn.turn_id => return None,
        Open::Unknown(status) => {
            return Some(ui::note(
                k,
                &format!("This turn has a status this version doesn’t recognize ({status})."),
            ));
        }
    };
    let name = agent(&chat.thread.agent);
    let (title, detail) = match status {
        Status::Failed => ("This turn failed", reason(&name, turn.error.as_deref())),
        Status::Interrupted => (
            "This turn was interrupted",
            match turn.error.as_deref() {
                None | Some("interrupted" | "worker_lost") => {
                    "The reply may be incomplete. Check any file changes before you retry.".into()
                }
                error => reason(&name, error),
            },
        ),
        Status::Cancelled => return Some(ui::note(k, "You stopped this turn.")),
        _ => return None,
    };
    let callout = if *status == Status::Failed {
        Callout::danger().wrap_anywhere()
    } else {
        Callout::warning().wrap_anywhere()
    };
    Some(
        callout
            .title(title)
            .description(detail)
            .build(k)
            .role("group"),
    )
}

/// The server reports a code, never a provider's own words.
fn reason(name: &str, code: Option<&str>) -> String {
    let check = "Check the messages and any file changes before you retry.";
    match code {
        Some("reauth_required") => format!("{name} needs you to sign in again. Reconnect the account in Settings, then retry."),
        Some("rate_limited") => format!("{name} is getting too many requests. Wait a few minutes, then retry."),
        Some("usage_limit") => format!("The {name} account reached its usage limit. Check when it resets, then retry."),
        Some("model_unavailable") => "That model isn’t available for this account. Start a new conversation with another model.".into(),
        Some("timeout") => format!("{name} took too long. {check}"),
        Some("resume_unavailable") => format!("{name} has no session to go on from. Choose Retry, or start a new conversation."),
        Some("sandbox_unavailable") => format!("The computer that runs this conversation couldn’t isolate {name}, so it didn’t run. Use another agent or device."),
        Some("busy") => "Something else was using the project’s folder. Wait for it to finish, then retry.".into(),
        Some("agent_unavailable") => format!("{name} isn’t set up on the computer that runs this conversation."),
        Some("network_disabled") => "Agents can’t use the network on the computer that runs this conversation.".into(),
        Some("checkout_unavailable") => "The folder this works in was moved, replaced or removed. If it’s the project’s folder, check it in Settings. If it was a worktree, start a new conversation.".into(),
        Some("untrusted") => "The project isn’t trusted on the computer that runs this conversation.".into(),
        Some("worker_failed") | None => format!("{name} stopped unexpectedly. {check}"),
        Some(other) => format!("{name} stopped with the code “{other}”. {check}"),
    }
}

#[derive(Clone, Copy)]
enum Branching {
    Retry,
    Fork,
    Rewind,
}

impl Branching {
    fn key(self, turn_id: &str) -> String {
        match self {
            Self::Retry => format!("retry-turn-{turn_id}"),
            Self::Fork => format!("fork-{turn_id}"),
            Self::Rewind => format!("rewind-{turn_id}"),
        }
    }
}

/// The turn in a key, when this method is the one behind it.
pub fn subject<'a>(method: &str, key: &'a str) -> Option<&'a str> {
    let prefix = match method {
        m if m == TURN_RETRY.name() => "retry-turn-",
        m if m == THREAD_FORK.name() => "fork-",
        m if m == THREAD_REWIND.name() => "rewind-",
        _ => return None,
    };
    key.strip_prefix(prefix)
}

/// Only finished turns of a conversation this device runs can start another.
fn branchable(app: &App, chat: &Chat, turn: &Turn) -> bool {
    let thread = &chat.thread;
    app.owns(thread)
        && thread.imported.is_none()
        && thread.parent.is_none()
        && turn.number > 0
        && turn.status.activity() == Activity::Finished
}

fn offer(app: &App, chat: &Chat, turn_id: &str, kind: Branching, about: &str, k: &Kit) -> El {
    let project = chat.thread.project_id.as_deref();
    let (label, allowed) = match kind {
        Branching::Retry => ("Retry", app.allows(TURN_RETRY, project)),
        Branching::Fork => ("Fork here", app.allows(THREAD_FORK, project)),
        Branching::Rewind => ("Rewind to here", app.allows(THREAD_REWIND, project)),
    };
    let key = kind.key(turn_id);
    let busy = app.features.transcript.sending.contains(&key) || ask::unconfirmed(app, &key);
    let turn = turn_id.to_owned();
    quiet_about(
        k,
        &key,
        label,
        allowed && !chat.active() && !busy,
        about,
        move |app, _| confirm(app, kind, &turn),
    )
}

fn confirm(app: &mut App, kind: Branching, turn_id: &str) {
    let Some(chat) = &app.features.transcript.chat else {
        return;
    };
    let thread = &chat.thread;
    let target = Target {
        thread_id: thread.thread_id.clone(),
        turn_id: turn_id.to_owned(),
        // What the person is looking at. The server refuses if it moved on.
        head: thread.turn_id.clone(),
        project: thread.project_id.clone(),
    };
    let (title, body, action) = match kind {
        Branching::Retry => (
            "Retry this prompt?",
            "This starts a new conversation with the messages before this turn and sends the \
             same prompt again, with no more access than it had. Files stay as they are now, so \
             check for changes this turn already made. This conversation stays as it is.",
            "Retry",
        ),
        Branching::Fork => (
            "Fork from here?",
            "This makes a new conversation with the messages up to this turn. It waits for your \
             next message and starts without access to the project. Files aren’t restored. This \
             conversation stays as it is.",
            "Fork",
        ),
        Branching::Rewind => (
            "Rewind to here?",
            "This makes a new conversation that ends at this turn, without access to the project, \
             and archives this one. Later messages stay readable in the archive. Files aren’t \
             restored.",
            "Rewind",
        ),
    };
    app.ask(Confirm {
        title: title.into(),
        body: body.into(),
        action: action.into(),
        danger: false,
        run: Box::new(move |app| start(app, kind, target)),
    });
}

struct Target {
    thread_id: String,
    turn_id: String,
    head: String,
    project: Option<String>,
}

fn start(app: &mut App, kind: Branching, target: Target) {
    let Target {
        thread_id,
        turn_id,
        head,
        project,
    } = target;
    let request_id = fresh_id();
    let key = kind.key(&turn_id);
    ask::begin(app, &key, &request_id);
    let source = thread_id.clone();
    let words = composer::words(app, &source);
    let turn = turn_id.clone();
    let done = move |app: &mut App, reply| branched(app, &source, &words, kind, &turn, reply);
    let (project, head) = (project.as_deref(), Some(head));
    match kind {
        Branching::Retry => {
            let input = RetryTurn {
                request_id,
                thread_id,
                turn_id,
                expected_head_turn_id: head,
            };
            app.send(TURN_RETRY, input, project, "Retry a prompt", done);
        }
        Branching::Fork => {
            let input = ForkThread {
                request_id,
                thread_id,
                turn_id,
                expected_head_turn_id: head,
            };
            app.send(THREAD_FORK, input, project, "Fork a conversation", done);
        }
        Branching::Rewind => {
            let input = RewindThread {
                request_id,
                thread_id,
                turn_id,
                expected_head_turn_id: head,
            };
            app.send(THREAD_REWIND, input, project, "Rewind a conversation", done);
        }
    }
}

/// A repeated command got its answer. Its first reply was lost, so the person
/// is still looking at the conversation it was about.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    let kind = match item.method.as_str() {
        m if m == TURN_RETRY.name() => Branching::Retry,
        m if m == THREAD_FORK.name() => Branching::Fork,
        m if m == THREAD_REWIND.name() => Branching::Rewind,
        _ => return,
    };
    let (Ok(input), Ok(receipt)) = (item.value(), HistoryReceipt::deserialize(value)) else {
        return;
    };
    if let (Some(source), Some(turn)) = (input["threadId"].as_str(), input["turnId"].as_str()) {
        let key = kind.key(turn);
        app.features.transcript.refused.remove(&key);
        branched(app, source, "", kind, turn, Ok(receipt));
    }
}

/// A new conversation made from this one, about to be opened.
pub struct Branch {
    source: String,
    thread: String,
    /// What was in the message box when it was asked for.
    words: String,
    /// The part of the page with the control that asked.
    pub from: String,
    /// The turn that started in it, if one did.
    turn: Option<String>,
    rewound: bool,
}

/// Open it, unless the person went on with something else. `near` is false
/// when they did so on the same page.
pub fn enter(app: &mut App, branch: Branch, near: bool) {
    let source = Place::Thread(branch.source.clone());
    if app.thread_id() != Some(&*branch.source) {
        return app.notify("Your new conversation is ready in the sidebar.");
    }
    // What's typed next would end up in the other conversation.
    if !near || composer::words(app, &branch.source) != branch.words {
        return app.notify(
            "Your new conversation is ready in the sidebar. This one stayed open because you’re working in it.",
        );
    }
    if branch.rewound {
        // The old one is archived, so its draft would be out of sight.
        composer::carry(app, &source, &branch.thread);
    }
    app.open_thread(branch.thread);
    if let Some(turn) = branch.turn {
        app.features.transcript.expect(turn);
    }
    app.say.push("New conversation opened.".into());
    app.follow = Some(("composer-text".into(), &["main"]));
}

/// `words` were in the message box when this was asked for.
fn branched(
    app: &mut App,
    source: &str,
    words: &str,
    kind: Branching,
    turn: &str,
    reply: Result<HistoryReceipt, Failure>,
) {
    let key = kind.key(turn);
    app.features.transcript.sending.remove(&key);
    let here = app.thread_id() == Some(source);
    match reply {
        // Whether to open it depends on where the person is typing.
        Ok(receipt) => {
            app.branch = Some(Branch {
                source: source.to_owned(),
                words: words.to_owned(),
                from: format!("end-{turn}"),
                turn: matches!(kind, Branching::Retry).then_some(receipt.turn_id),
                rewound: matches!(kind, Branching::Rewind),
                thread: receipt.thread_id,
            });
        }
        Err(failure) if !here => app.missed("That didn’t work", &failure),
        Err(failure) => {
            let state = &mut app.features.transcript;
            if failure.is("stale_turn") {
                state.news = Some(
                    "This conversation had new messages, so nothing was done. It’s up to date \
                     now. Check the latest turn, then try again.",
                );
                // Its turn is an earlier one now, which hides these buttons.
                app.pass(key, "transcript-news-close");
            } else {
                state.refused.insert(key, failure);
            }
            load::newest(app);
        }
    }
}
