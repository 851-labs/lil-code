//! Requests that need a person: approvals and questions, here or on the
//! device that runs the conversation. Nothing here is ever assumed answered.

use super::{
    State,
    action::{self, Action},
    chat::Chat,
    load, message, turns,
};
use crate::ui::Says as _;
use crate::{App, app::now_ms, ui};
use lil_rune_core::{
    Failure, Gate, Prepared, fresh_id,
    model::{Approval, Kept, Open},
    protocol::{
        Ack, AnswerQuestion, Decision, DismissQuestion, ListApprovals, Question, QuestionAnswer,
        QuestionField, Remote as To, Respond, Status,
        methods::{
            APPROVAL_RESPOND, QUESTION_DISMISS, QUESTION_RESPOND, REMOTE_APPROVAL_LIST,
            REMOTE_APPROVAL_RESPOND,
        },
    },
};
use rune::{Cx, El, Key, KeyEvent, TextEdit, Tx, col, row, text};
use rune_kit::{
    ButtonVariant, Callout, Collapsible, Kit, RadioGroup, RadioItem, TextArea,
    diff::{DiffState, DiffView, FileDiff},
};
use serde::Deserialize;
use serde_json::Value;
use std::{collections::HashMap, time::SystemTime};

/// The longest typed answer, in bytes.
const ANSWER: usize = 4096;
/// How long a request stays on screen before it can be answered, so a press
/// meant for something else can't land on it.
const SETTLE: u64 = 1000;
/// Rune cuts longer lines in a diff.
const LINE: usize = 4096;

/// Requests waiting on the device that runs this conversation.
#[derive(Default)]
pub struct Remote {
    pub gate: Gate,
    /// Whether that device may be waiting for someone.
    wanted: bool,
    /// Its last answer. `None` until it's reached, and again when it isn't.
    pub pending: Option<Vec<Approval>>,
    failure: Option<Failure>,
}

impl Remote {
    pub fn new(gate: Gate) -> Self {
        Self {
            gate,
            ..Self::default()
        }
    }

    pub fn shows(&self) -> bool {
        self.wanted
    }

    #[cfg(test)]
    pub fn answer(&mut self, pending: Vec<Approval>) {
        self.wanted = true;
        self.failure = None;
        self.pending = Some(pending);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Live {
    owner_id: String,
    pending: Vec<Approval>,
}

/// Ask the owner what it's waiting for. Its reply is never kept as a grant.
pub fn check_owner(app: &mut App) {
    let Some(chat) = &app.features.transcript.chat else {
        return;
    };
    let thread = &chat.thread;
    let waiting = !matches!(
        thread.status,
        Open::Known(status) if status != Status::Waiting
    );
    let wanted = waiting && thread.imported.is_none() && !app.owns(thread);
    let (owner_id, thread_id) = (thread.owner_id.clone(), thread.thread_id.clone());
    let project = thread.project_id.clone();
    let allowed = app.allows(REMOTE_APPROVAL_LIST, project.as_deref());
    let state = &mut app.features.transcript;
    if state.remote.wanted != wanted {
        state.remote.gate.reset();
        state.remote.wanted = wanted;
        state.remote.pending = None;
        state.remote.failure = None;
        state.arrange();
    }
    if !wanted || !allowed {
        return;
    }
    let Some(ticket) = state.remote.gate.begin() else {
        return;
    };
    let input = To {
        owner_id: owner_id.clone(),
        command: ListApprovals {
            thread_id: thread_id.clone(),
        },
    };
    app.load(
        REMOTE_APPROVAL_LIST,
        input,
        project.as_deref(),
        move |app, reply: Result<Live, Failure>| {
            let state = &mut app.features.transcript;
            let Some(again) = state.remote.gate.finish(ticket) else {
                return;
            };
            state.remote.failure = None;
            state.remote.pending = match reply {
                Ok(live) if live.owner_id == owner_id => Some(live.pending),
                Ok(_) => {
                    state.remote.failure = Some(Failure::Unreadable);
                    None
                }
                // It expired while the owner was being asked.
                Err(failure) if failure.is("stale_approval") => Some(vec![]),
                Err(failure) => {
                    state.remote.failure = Some(failure);
                    None
                }
            };
            state.arrange();
            prepare(state);
            if again {
                check_owner(app);
            }
        },
    );
}

/// Note when each request appeared, and work out file changes once per
/// request, not on every frame.
pub fn prepare(state: &mut State) {
    let ids: Vec<_> = waiting(state).map(|a| a.approval_id.clone()).collect();
    state.seen.retain(|id, _| ids.contains(id));
    for id in ids {
        state.seen.entry(id).or_insert_with(now_ms);
    }
    let Some(approval) = waiting(state).next().cloned() else {
        return;
    };
    if state.diff_for == approval.approval_id {
        return;
    }
    let changes = match action::read(&approval) {
        Some(Action::Files(changes)) => changes,
        _ => vec![],
    };
    state.diff_differs = false;
    let mut plain = |words: &str| {
        let shown = ui::visible(words);
        state.diff_differs |= shown != words || words.lines().any(|line| line.len() > LINE);
        shown
    };
    let files = changes
        .iter()
        .map(|c| {
            let old = plain(c.old.as_deref().unwrap_or(""));
            FileDiff::from_texts(&*plain(&c.path), &old, &plain(&c.new))
        })
        .collect();
    state.diff = DiffState::new(files);
    // A long line must not hide its end past the edge.
    state.diff.set_wrap(true);
    state.diff_for = approval.approval_id;
}

/// Whether a request has been on screen long enough to answer.
pub fn settled_in(state: &State, id: &str, now: u64) -> bool {
    state.seen.get(id).is_some_and(|at| now >= at + SETTLE)
}

pub fn waiting(state: &State) -> impl Iterator<Item = &Approval> {
    let here = state.chat.iter().flat_map(|chat| &chat.pending);
    here.chain(state.remote.pending.iter().flatten())
}

/// Redraw when a countdown changes, and exactly when it ends.
pub fn wake(state: &State, chat: &Chat, now: u64, cx: &Cx<App>) {
    let question = state
        .activity
        .get(&chat.thread.turn_id)
        .and_then(|recorded| recorded.question())
        .map(|question| question.expires_at);
    let next = waiting(state)
        .map(|approval| approval.expires_at)
        .chain(question)
        .filter(|at| *at > now)
        .map(|at| at - (at - now - 1) / 1000 * 1000)
        .chain(
            state
                .seen
                .values()
                .map(|at| at + SETTLE)
                .filter(|at| *at > now),
        )
        .min();
    if let Some(at) = next.and_then(|at| i64::try_from(at).ok()) {
        cx.wake_at_unix(at);
    }
}

fn countdown(expires_at: u64, now: u64) -> String {
    let left = expires_at.saturating_sub(now).div_ceil(1000);
    format!("Expires in {}:{:02}", left / 60, left % 60)
}

/// The buttons go once an answer is sent. Without this, focus would land on
/// Stop, where one more press of Space ends the turn.
fn leave(tx: &mut Tx) {
    tx.focus("composer-text", true);
}

fn clock(tx: &Tx) -> u64 {
    tx.wall_time()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

// Approvals

pub fn approval(app: &App, chat: &Chat, id: &str, k: &Kit, now: u64) -> El {
    let state = &app.features.transcript;
    let Some(approval) = waiting(state).find(|a| a.approval_id == id) else {
        return col();
    };
    let owner = (!app.owns(&chat.thread)).then(|| chat.thread.owner_id.clone());
    let project = chat.thread.project_id.as_deref();
    let allowed = match owner {
        Some(_) => app.allows(REMOTE_APPROVAL_RESPOND, project),
        None => app.allows(APPROVAL_RESPOND, project),
    };
    let known = action::read(approval).filter(|_| action::belongs(approval, chat));
    let agent = turns::agent(&approval.agent);
    let title = match &known {
        Some(Action::Demo(_)) => format!("{agent} wants to run a test action"),
        Some(Action::Command { .. }) => format!("{agent} wants to run a command"),
        Some(Action::Files(changes)) if changes.len() == 1 => {
            format!("{agent} wants to change a file")
        }
        Some(Action::Files(changes)) => {
            format!("{agent} wants to change {} files", changes.len())
        }
        None => format!("{agent} is asking for something unfamiliar"),
    };
    let expired = now >= approval.expires_at;
    let left = if expired {
        "Expired".to_owned()
    } else {
        countdown(approval.expires_at, now)
    };
    let mut card = asking(k, &title, &left);
    if let Some(owner) = &owner {
        card = card.child(fact(k, "Device", &turns::device(owner)));
    }
    card = card.child(fact(k, "Folder", &approval.cwd));
    card = match &known {
        Some(action) => card.children(describe(app, &approval.approval_id, action, k)),
        None => card.child(ui::note(
            k,
            "This version can’t tell exactly what this would do, so it can’t be allowed here. \
             Deny it, stop the turn, or let it expire.",
        )),
    };
    card = card.child(request(state, approval, known.is_none(), k));

    let sending = state.sending.contains(id);
    // An answer that may have arrived matters more than the clock.
    if unconfirmed(app, id) {
        return card.child(match &owner {
            Some(owner) => unreached(k, owner, true),
            None => Callout::warning()
                .wrap_anywhere()
                .says(
                    "Your answer wasn’t confirmed",
                    "The action may have run. Check before you rely on it.",
                )
                .build(k)
                .role("alert"),
        });
    }
    if state.answered.contains(id) {
        return card.child(ui::note(k, "Your answer was sent."));
    }
    if expired && !sending {
        return card.child(ui::note(
            k,
            "This request expired. Unless someone answered it elsewhere, it wasn’t allowed.",
        ));
    }
    if !allowed {
        return card.child(ui::note(k, "This connection can’t answer requests."));
    }
    if let Some(failure) = state.refused.get(id) {
        card = card.child(ui::failure(k, failure));
    }
    let ready = !sending && settled_in(state, id, now);
    let mut actions = row().w_full().gap(8.0).justify_end().flex_wrap();
    if approval.can_deny() {
        actions = actions.child(decide(k, approval, &owner, Decision::Deny, ready));
    }
    // A change can be allowed only beside the diff that shows it.
    let shown = !matches!(known, Some(Action::Files(_))) || state.diff_for == id;
    if known.is_some() && shown && approval.can_allow() {
        actions = actions.child(decide(k, approval, &owner, Decision::AllowOnce, ready));
    }
    if sending {
        actions = actions.child(text("Sending…").font(k.ty.ui).color(k.c.text_muted));
    }
    card.child(actions.key("actions"))
}

/// The frame around anything waiting for an answer.
fn asking(k: &Kit, title: &str, left: &str) -> El {
    ui::card(k)
        .border(1.0, k.c.border_strong)
        .role("group")
        .live_region(rune::LiveRegion::Polite)
        .label(title.to_owned())
        .child(
            row()
                .w_full()
                .gap(12.0)
                .items_start()
                .child(
                    text(title.to_owned())
                        .font(k.ty.body_medium)
                        .color(k.c.text_base)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                )
                .child(
                    // Center on the title's first line.
                    row().h(24.0).items_center().child(
                        text(left.to_owned())
                            .font(k.ty.small)
                            .color(k.c.text_muted)
                            .role("timer")
                            // It would be read out every second.
                            .live_region(rune::LiveRegion::Off),
                    ),
                ),
        )
}

fn fact(k: &Kit, name: &str, value: &str) -> El {
    row()
        .w_full()
        .gap(12.0)
        .items_start()
        .child(
            text(name.to_owned())
                .font(k.ty.ui)
                .color(k.c.text_muted)
                .w(56.0),
        )
        .child(
            text(ui::visible(value))
                .font(k.ty.ui)
                .color(k.c.text_base)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap_anywhere()
                .selectable(true),
        )
}

const DIFF: &str = "proposed-diff";

/// The diff scrolls inside what has focus, where Rune's own keys don't reach.
fn scroll_diff(_: &mut App, key: &KeyEvent, tx: &mut Tx) -> bool {
    let rows = format!("{DIFF}/scroll");
    if key.mods.ctrl || key.mods.alt || key.mods.cmd {
        return false;
    }
    match key.key {
        Key::PageDown => tx.scroll_page(rows, 1),
        Key::PageUp => tx.scroll_page(rows, -1),
        Key::Down => tx.scroll_by_f64(rows, None, Some(40.0)),
        Key::Up => tx.scroll_by_f64(rows, None, Some(-40.0)),
        Key::Home => tx.scroll_to_y(rows, 0.0),
        Key::End => tx.scroll_to_bottom_instant(rows),
        _ => return false,
    }
    true
}

fn describe(app: &App, id: &str, action: &Action, k: &Kit) -> Vec<El> {
    match action {
        Action::Demo(words) => vec![message::block(k, "approval-action", "What it asks", words)],
        Action::Command { command, isolated } => vec![
            message::block(k, "approval-action", "Command", command),
            ui::note(
                k,
                if *isolated {
                    "Runs offline in a temporary copy. Files it changes aren’t saved to your folder."
                } else {
                    "Runs directly in this folder and can change your files."
                },
            ),
        ],
        Action::Files(changes) => {
            let mut parts: Vec<El> = changes
                .iter()
                .map(|change| {
                    let name = if change.old.is_some() {
                        "Change"
                    } else {
                        "Create"
                    };
                    fact(k, name, &change.path)
                })
                .collect();
            // The drawn diff belongs to one request. Never show it for another.
            if app.features.transcript.diff_for != id {
                parts.push(ui::note(
                    k,
                    "Answer the request before this one to see its changes.",
                ));
                return parts;
            }
            let lines: usize = app
                .features
                .transcript
                .diff
                .files()
                .iter()
                .flat_map(|file| &file.hunks)
                .map(|hunk| hunk.lines.len() + 1)
                .sum();
            let height = lines as f32 * 20.0 + changes.len() as f32 * 40.0;
            parts.push(
                // The ring is on a box of its own, since the diff's rounded edge
                // would cut it off.
                col()
                    .key("approval-diff")
                    .w_full()
                    .radius(k.radius.sm)
                    .role("document")
                    .label("Proposed changes")
                    // Lines can wrap, so how tall it is can't be told from here.
                    .focusable(true)
                    .focus_ring(2.0, 1.0, k.c.border_focus)
                    .on_key(scroll_diff)
                    .child(
                        col()
                            .key("edge")
                            .w_full()
                            .h(height.clamp(80.0, 360.0))
                            .radius(k.radius.sm)
                            .border(1.0, k.c.border_weak)
                            .clip_rounded(k.radius.sm)
                            .child(
                                DiffView::new(
                                    |app: &App| &app.features.transcript.diff,
                                    |app: &mut App| &mut app.features.transcript.diff,
                                )
                                .key(DIFF)
                                .build(app, k),
                            ),
                    ),
            );
            if height > 360.0 {
                parts.push(ui::more(k));
            }
            if app.features.transcript.diff_differs {
                parts.push(ui::note(
                    k,
                    "Hidden characters are spelled out here, and very long lines are cut. The \
                     full request below has everything.",
                ));
            }
            parts
        }
    }
}

/// Everything the agent sent, exactly.
fn request(state: &State, approval: &Approval, unfamiliar: bool, k: &Kit) -> El {
    let raw = serde_json::to_string_pretty(&approval.action).unwrap_or_default();
    // Never let a summary stand in for details it doesn't mention.
    if unfamiliar || action::detailed(approval) || state.diff_differs {
        return ui::field(
            k,
            "Full request",
            message::block(k, "approval-raw", "Full request", &raw),
        );
    }
    let key = format!("raw-{}", approval.approval_id);
    let open = state.open.contains(&key);
    let toggled = key.clone();
    Collapsible::new("Full request", open)
        .key(key)
        .ghost()
        .arrow_always()
        .on_toggle(move |app: &mut App| app.features.transcript.toggle(&toggled))
        .child(message::block(k, "approval-raw", "Full request", &raw))
        .build(k)
}

fn decide(
    k: &Kit,
    approval: &Approval,
    owner: &Option<String>,
    decision: Decision,
    ready: bool,
) -> El {
    let (key, label, variant) = match decision {
        Decision::AllowOnce => ("approval-allow", "Allow once", ButtonVariant::Contrast),
        Decision::Deny => ("approval-deny", "Deny", ButtonVariant::Neutral),
    };
    let (approval, owner) = (approval.clone(), owner.clone());
    ui::button(k, key, label, variant, ready, move |app, tx| {
        // The answer must be about exactly what was on screen, in time.
        let state = &app.features.transcript;
        if !settled_in(state, &approval.approval_id, clock(tx)) {
            return;
        }
        let same = waiting(state).any(|current| *current == approval);
        if !same || clock(tx) >= approval.expires_at {
            app.features.transcript.news = Some("That request already ended. Nothing was sent.");
            return load::newest(app);
        }
        respond(app, &approval, owner.clone(), decision);
        leave(tx);
    })
}

fn respond(app: &mut App, approval: &Approval, owner: Option<String>, decision: Decision) {
    let label = match decision {
        Decision::AllowOnce => "Allow one action",
        Decision::Deny => "Deny one action",
    };
    let input = Respond {
        request_id: fresh_id(),
        thread_id: approval.thread_id.clone(),
        turn_id: approval.turn_id.clone(),
        approval_id: approval.approval_id.clone(),
        decision,
    };
    let key = approval.approval_id.clone();
    begin(app, &key, &input.request_id);
    let project = project(app);
    let from = app.features.transcript.thread_id.clone();
    let done = move |app: &mut App, reply: Result<Ack, Failure>| {
        settled(app, from.as_deref(), &key, reply);
    };
    match owner {
        Some(owner_id) => {
            let input = To {
                owner_id,
                command: input,
            };
            app.send(
                REMOTE_APPROVAL_RESPOND,
                input,
                project.as_deref(),
                label,
                done,
            );
        }
        None => app.send(APPROVAL_RESPOND, input, project.as_deref(), label, done),
    }
}

fn project(app: &App) -> Option<String> {
    let chat = app.features.transcript.chat.as_ref()?;
    chat.thread.project_id.clone()
}

pub fn begin(app: &mut App, key: &str, request_id: &str) {
    let state = &mut app.features.transcript;
    state.sending.insert(key.to_owned());
    state.refused.remove(key);
    state.requests.insert(key.to_owned(), request_id.to_owned());
}

/// Whether the last command for this is still in the recovery list.
pub fn unconfirmed(app: &App, key: &str) -> bool {
    let request = app.features.transcript.requests.get(key);
    app.unresolved
        .iter()
        .any(|open| request == Some(&open.item.request_id) || answers(&open.item, key))
}

/// Whether a saved command is the one behind this key. It can be from an
/// earlier launch.
fn answers(item: &Prepared, key: &str) -> bool {
    let Ok(input) = item.value() else {
        return false;
    };
    let is = |input: &Value, name: &str, id: &str| input[name].as_str() == Some(id);
    let method = item.method.as_str();
    if let Some(turn) = turns::subject(method, key) {
        return is(&input, "turnId", turn);
    }
    let methods = [
        APPROVAL_RESPOND.name(),
        REMOTE_APPROVAL_RESPOND.name(),
        QUESTION_RESPOND.name(),
        QUESTION_DISMISS.name(),
    ];
    let command = input.get("command").unwrap_or(&input);
    methods.contains(&method)
        && ["approvalId", "questionId"]
            .iter()
            .any(|name| is(command, name, key))
}

/// `from` is the conversation that was open when this was sent.
fn settled(app: &mut App, from: Option<&str>, key: &str, reply: Result<Ack, Failure>) {
    let state = &mut app.features.transcript;
    state.sending.remove(key);
    if state.thread_id.as_deref() != from {
        if reply.is_ok() {
            state.answered.insert(key.to_owned());
        }
        if let Err(failure) = reply {
            app.missed("Your answer wasn’t used", &failure);
        }
        return;
    }
    if reply.is_ok() {
        state.answered.insert(key.to_owned());
    }
    if let Err(failure) = reply {
        if ["stale_approval", "stale_question", "stale_turn"]
            .iter()
            .any(|code| failure.is(code))
        {
            state.news = Some("That request already ended. Here’s the latest.");
        } else {
            state.refused.insert(key.to_owned(), failure);
        }
    }
    load::newest(app);
}

// The device that runs the conversation

pub fn remote(app: &App, chat: &Chat, k: &Kit) -> El {
    let state = &app.features.transcript;
    let device = turns::device(&chat.thread.owner_id);
    if !app.allows(REMOTE_APPROVAL_LIST, chat.thread.project_id.as_deref()) {
        return ui::note(
            k,
            &format!("{device} may be waiting for an answer. Answer it there."),
        );
    }
    let check = row().child(ui::button(
        k,
        "remote-check",
        "Check again",
        ButtonVariant::Neutral,
        !state.remote.gate.busy(),
        |app, _| check_owner(app),
    ));
    match (&state.remote.failure, &state.remote.pending) {
        (Some(failure), _) => {
            let offline = matches!(failure, Failure::Unconfirmed | Failure::Offline)
                || failure.is("owner_unavailable");
            col()
                .w_full()
                .gap(8.0)
                .child(if offline {
                    unreached(k, &chat.thread.owner_id, false)
                } else {
                    ui::failure(k, failure)
                })
                .child(check)
        }
        (None, None) => ui::loading(k, &format!("Asking {device} what it needs")),
        (None, Some(pending)) if pending.is_empty() => col()
            .w_full()
            .gap(8.0)
            .child(ui::note(
                k,
                &format!(
                    "{device} has no action to approve. If it’s asking a question, answer it there."
                ),
            ))
            .child(check),
        (None, Some(_)) => check,
    }
}

/// Silence from the owner says nothing about what was decided.
fn unreached(k: &Kit, owner: &str, answered: bool) -> El {
    let device = turns::device(owner);
    let (title, words) = if answered {
        (
            format!("{device} didn’t confirm your answer"),
            "It may or may not have arrived, so the action may have run. Check there before you \
             rely on it.",
        )
    } else {
        (
            format!("Can’t reach {device}"),
            "Nothing is known to be allowed or denied. Any request keeps waiting there until it \
             expires.",
        )
    };
    Callout::warning()
        .wrap_anywhere()
        .says(title, words)
        .build(k)
        .role("alert")
}

// Questions

#[derive(Default)]
pub struct Draft {
    question_id: String,
    expires_at: u64,
    fields: Vec<Answering>,
}

struct Answering {
    /// An option by position, or the person's own words.
    choice: Option<Choice>,
    words: TextEdit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Choice {
    Option(usize),
    Own,
}

impl Draft {
    fn new(question: &Question) -> Self {
        let fields = question.fields.iter().map(|field| Answering {
            choice: field.options.is_empty().then_some(Choice::Own),
            words: TextEdit::new(""),
        });
        Self {
            question_id: question.question_id.clone(),
            expires_at: question.expires_at,
            fields: fields.collect(),
        }
    }

    /// Whether the person typed something that could still be sent.
    fn worth_keeping(&self, now: u64) -> bool {
        self.expires_at > now && self.fields.iter().any(|f| !f.words.text.trim().is_empty())
    }

    /// One valid answer per field, or `None`.
    fn answers(&self, question: &Question) -> Option<Vec<QuestionAnswer>> {
        if self.question_id != question.question_id || self.fields.len() != question.fields.len() {
            return None;
        }
        let pairs = self.fields.iter().zip(&question.fields);
        pairs
            .map(|(given, field)| {
                let value = match given.choice? {
                    Choice::Option(at) => field.options.get(at)?.label.clone(),
                    Choice::Own => own(field, &given.words.text)?,
                };
                Some(QuestionAnswer {
                    field_id: field.field_id.clone(),
                    value,
                })
            })
            .collect()
    }
}

/// Show the answer in progress for this question, and set any other aside.
pub fn follow(state: &mut State, question: &Question) {
    if state.draft.question_id != question.question_id {
        set_aside(state);
        let kept = state.kept.remove(&question.question_id);
        state.draft = kept
            .filter(|draft| draft.fields.len() == question.fields.len())
            .unwrap_or_else(|| Draft::new(question));
    }
}

/// Keep a typed answer until its question ends, wherever the person goes.
pub fn set_aside(state: &mut State) {
    let now = now_ms();
    state.kept.retain(|_, draft| draft.worth_keeping(now));
    let draft = std::mem::take(&mut state.draft);
    if draft.worth_keeping(now) {
        state.kept.insert(draft.question_id.clone(), draft);
    }
}

/// Answers that were typed and never sent.
pub fn unsent(state: &State) -> bool {
    let now = now_ms();
    let drafts = state.kept.values().chain([&state.draft]);
    drafts
        .filter(|draft| !state.answered.contains(&draft.question_id))
        .any(|draft| draft.worth_keeping(now))
}

fn own(field: &QuestionField, words: &str) -> Option<String> {
    let words = words.trim();
    let fits = !words.is_empty() && words.len() <= ANSWER && !words.contains('\0');
    (field.allow_text && fits).then(|| words.to_owned())
}

/// Whether this build can answer the question as the protocol defines it.
fn familiar(question: &Question, chat: &Chat) -> bool {
    let mut ids: HashMap<&str, ()> = HashMap::new();
    question.thread_id == chat.thread.thread_id
        && question.turn_id == chat.thread.turn_id
        && (1..=3).contains(&question.fields.len())
        && question.fields.iter().all(|field| {
            ids.insert(&field.field_id, ()).is_none()
                && (field.allow_text || !field.options.is_empty())
        })
}

pub fn question(app: &App, chat: &Chat, k: &Kit, now: u64) -> El {
    let state = &app.features.transcript;
    let recorded = state.activity.get(&chat.thread.turn_id);
    let Some(pending) = recorded.and_then(|recorded| recorded.pending.as_ref()) else {
        return col();
    };
    let agent = turns::agent(&chat.thread.agent);
    let question = match pending {
        Kept::Known(question) if familiar(question, chat) => question,
        other => {
            let raw = match other {
                Kept::Known(question) => serde_json::to_string_pretty(question),
                Kept::Unknown(value) => serde_json::to_string_pretty(value),
            };
            return asking(k, &format!("{agent} is asking something unfamiliar"), "")
                .child(ui::note(
                    k,
                    "This version can’t answer it. Stop the turn, or let the question expire.",
                ))
                .child(message::block(
                    k,
                    "question-raw",
                    "Full question",
                    &raw.unwrap_or_default(),
                ));
        }
    };
    let id = &question.question_id;
    let project = chat.thread.project_id.as_deref();
    let expired = now >= question.expires_at;
    let left = if expired {
        "Expired".to_owned()
    } else {
        countdown(question.expires_at, now)
    };
    let mut card = asking(k, &format!("{agent} has a question"), &left);
    let sending = state.sending.contains(id);
    let unsure = unconfirmed(app, id);
    let ready = !sending && !expired && !unsure && !state.answered.contains(id);
    let may_answer = app.allows(QUESTION_RESPOND, project);
    for (i, field) in question.fields.iter().enumerate() {
        card = card.child(answering(&state.draft, i, field, ready && may_answer, k));
    }
    if unsure {
        return card.child(
            Callout::warning()
                .wrap_anywhere()
                .says(
                    "Your answer wasn’t confirmed",
                    "The agent may already have it.",
                )
                .build(k)
                .role("alert"),
        );
    }
    if state.answered.contains(id) {
        return card.child(ui::note(k, "Your answer was sent."));
    }
    if expired && !sending {
        return card.child(ui::note(
            k,
            "This question expired. The agent continues without an answer.",
        ));
    }
    let may_skip = app.allows(QUESTION_DISMISS, project);
    if !may_answer && !may_skip {
        return card.child(ui::note(k, "This connection can’t answer questions."));
    }
    card = card.child(ui::note(
        k,
        "Your answer is saved with the conversation. Don’t include passwords or keys.",
    ));
    if let Some(failure) = state.refused.get(id) {
        card = card.child(ui::failure(k, failure));
    }
    let complete = state.draft.answers(question).is_some();
    let (answer, skip) = (question.clone(), question.clone());
    let mut actions = row()
        .key("actions")
        .w_full()
        .gap(8.0)
        .justify_end()
        .flex_wrap();
    if sending {
        actions = actions.child(text("Sending…").font(k.ty.ui).color(k.c.text_muted));
    }
    card.child(
        actions
            .child(ui::button(
                k,
                "question-skip",
                "Skip question",
                ButtonVariant::Ghost,
                ready && may_skip,
                move |app, tx| {
                    dismiss(app, &skip);
                    leave(tx);
                },
            ))
            .child(ui::button(
                k,
                "question-send",
                "Send answer",
                ButtonVariant::Contrast,
                ready && may_answer && complete,
                move |app, tx| {
                    if clock(tx) < answer.expires_at {
                        respond_question(app, &answer);
                        leave(tx);
                    }
                },
            )),
    )
}

fn answering(draft: &Draft, at: usize, field: &QuestionField, ready: bool, k: &Kit) -> El {
    let Some(given) = draft.fields.get(at) else {
        return col();
    };
    let mut body = col().w_full().gap(8.0);
    if !field.header.trim().is_empty() {
        body = body.child(
            text(ui::visible(&field.header))
                .font(k.ty.small_medium)
                .color(k.c.text_muted)
                .w_full()
                .wrap(),
        );
    }
    body = body.child(
        text(ui::visible(&field.question))
            .font(k.ty.body)
            .color(k.c.text_base)
            .w_full()
            .wrap(),
    );
    if !field.options.is_empty() {
        let mut group = RadioGroup::new()
            .key(format!("question-{at}"))
            .label(ui::visible(&field.question))
            .hide_label()
            .disabled(!ready);
        for (n, option) in field.options.iter().enumerate() {
            let mut item = RadioItem::new(
                ui::visible(&option.label),
                given.choice == Some(Choice::Option(n)),
            )
            .key(format!("option-{at}-{n}"))
            .on_select(move |app: &mut App| choose(app, at, Choice::Option(n)));
            item = if option.description.trim().is_empty() {
                // Tall enough to press without another line below it.
                let label = ui::visible(&option.label);
                item.label_with(move |style, color| {
                    col()
                        .min_h(24.0)
                        .child(text(label).font(style).color(color).wrap())
                })
            } else {
                item.description(ui::visible(&option.description))
            };
            group = group.item(item);
        }
        if field.allow_text {
            group = group.item(
                RadioItem::new("Something else", given.choice == Some(Choice::Own))
                    .description("Type your own answer")
                    .key(format!("option-{at}-own"))
                    .on_select(move |app: &mut App| choose(app, at, Choice::Own)),
            );
        }
        body = body.child(group.build(k));
    }
    if field.allow_text && given.choice == Some(Choice::Own) {
        let label = if field.options.is_empty() {
            ui::visible(&field.question)
        } else {
            format!("Your answer to: {}", ui::visible(&field.question))
        };
        body = body.child(ui::area(
            TextArea::new(&given.words)
                .label(label)
                .placeholder("Type an answer")
                .auto_grow(2, 6)
                .width(None)
                .return_inserts_newline(true)
                // Still there to read and copy once the question ends.
                .read_only(!ready)
                // Leaving the field here would drop whatever is typed next.
                .on_key(|_: &mut App, key: &rune::KeyEvent, _: &mut Tx| {
                    key.key == rune::Key::Escape
                })
                .on_edit_opt(move |app: &mut App| {
                    let fields = &mut app.features.transcript.draft.fields;
                    fields.get_mut(at).map(|given| &mut given.words)
                })
                .build(k),
            format!("answer-{at}"),
        ));
        if given.words.text.trim().len() > ANSWER {
            body = body.child(ui::note(k, "This is too long. Keep it under 4,096 bytes."));
        }
    }
    body
}

fn choose(app: &mut App, at: usize, choice: Choice) {
    if let Some(given) = app.features.transcript.draft.fields.get_mut(at) {
        given.choice = Some(choice);
    }
}

fn respond_question(app: &mut App, question: &Question) {
    let Some(answers) = app.features.transcript.draft.answers(question) else {
        return;
    };
    let input = AnswerQuestion {
        request_id: fresh_id(),
        thread_id: question.thread_id.clone(),
        turn_id: question.turn_id.clone(),
        question_id: question.question_id.clone(),
        answers,
    };
    let key = question.question_id.clone();
    begin(app, &key, &input.request_id);
    let project = project(app);
    let from = app.features.transcript.thread_id.clone();
    app.send(
        QUESTION_RESPOND,
        input,
        project.as_deref(),
        "Answer a question",
        move |app, reply| settled(app, from.as_deref(), &key, reply),
    );
}

fn dismiss(app: &mut App, question: &Question) {
    let input = DismissQuestion {
        request_id: fresh_id(),
        thread_id: question.thread_id.clone(),
        turn_id: question.turn_id.clone(),
        question_id: question.question_id.clone(),
    };
    let key = question.question_id.clone();
    begin(app, &key, &input.request_id);
    let project = project(app);
    let from = app.features.transcript.thread_id.clone();
    app.send(
        QUESTION_DISMISS,
        input,
        project.as_deref(),
        "Skip a question",
        move |app, reply| settled(app, from.as_deref(), &key, reply),
    );
}
