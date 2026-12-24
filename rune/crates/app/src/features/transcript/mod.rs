//! The open conversation: messages, plans, approvals and questions.

mod action;
mod activity;
mod ask;
mod attachments;
mod chat;
mod load;
mod message;
mod tables;
mod turns;

#[cfg(test)]
mod tests;

pub use turns::{Branch, enter};

use crate::{App, Hint, ui};
use activity::Recorded;
use attachments::File;
use chat::{Chat, Row};
use lil_rune_core::{
    Failure, Gate, Prepared,
    model::{Activity, Open},
    protocol::Status,
};
use rune::{Cx, El, GrowthSpec, ScrollSpec, Tx, col, row};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, Kit, diff::DiffState};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
};

/// Every method this feature owns, each reachable from its views.
pub const METHODS: &[&str] = &[
    "thread.read",
    "interaction.read",
    "attachment.read",
    "approval.respond",
    "question.respond",
    "question.dismiss",
    "turn.cancel",
    "turn.retry",
    "thread.fork",
    "thread.rewind",
    "remote.approval.list",
    "remote.approval.respond",
];

/// Whether the open conversation waits for an answer.
pub fn asks(app: &App) -> bool {
    let mut rows = app.features.transcript.rows.iter();
    rows.any(|row| matches!(row, Row::Approval(_) | Row::Question | Row::Remote))
}

/// Whether this message is in the open conversation, as far as it's loaded.
pub fn has(app: &App, thread: &str, item: &str) -> bool {
    let chat = app.features.transcript.chat.as_ref();
    chat.filter(|chat| chat.thread.thread_id == thread)
        .is_some_and(|chat| chat.items.iter().any(|known| known.item_id == item))
}

/// The row that waits for an answer.
pub const ASKING: &str = "asking";

/// The widest a line of the conversation gets.
const WIDTH: f32 = 760.0;
/// Beside it.
const SIDE: f32 = 24.0;
/// Start loading earlier messages before the reader reaches the top.
const NEAR_TOP: f32 = 600.0;

pub struct State {
    /// How many columns of a table fit.
    room: Cell<usize>,
    /// Tables were just written another way, for this many more turns of the
    /// window. A link in one is somewhere else then.
    rewrapped: Cell<u8>,
    /// The answer with focus, by its path, and the link in it.
    reading: Option<(String, String)>,
    /// A person pressed for the earlier messages on their way.
    asked_older: bool,
    /// The conversation everything below belongs to.
    thread_id: Option<String>,
    /// Bumped whenever the subject changes, for work outside a [`Gate`].
    visit: u64,
    newest: Gate,
    older: Gate,
    latest_activity: Gate,
    past_activity: Gate,
    remote: ask::Remote,

    chat: Option<Chat>,
    pub failure: Option<Failure>,
    older_failure: Option<Failure>,
    activity: HashMap<String, Recorded>,
    files: HashMap<String, File>,
    rows: Vec<Row>,

    /// Rows the person expanded.
    open: HashSet<String>,
    /// Whether the newest message is out of view.
    away: bool,
    /// Focus is in what waits for an answer.
    pub answering: bool,
    draft: ask::Draft,
    /// Typed answers to questions in other conversations, by question.
    kept: HashMap<String, ask::Draft>,
    /// When each waiting approval appeared, on the system clock.
    seen: HashMap<String, u64>,
    diff: DiffState,
    /// The approval `diff` belongs to.
    diff_for: String,
    /// The diff spells something out or cuts it.
    diff_differs: bool,

    /// Requests the server took an answer for.
    answered: HashSet<String>,
    /// Commands awaiting a reply, by what they act on.
    sending: HashSet<String>,
    /// The last request for each target, to recognize an unconfirmed one.
    requests: HashMap<String, String>,
    /// Why the last command for a target didn't work.
    refused: HashMap<String, Failure>,
    /// Something the person should know about this conversation.
    news: Option<&'static str>,
    /// The turn that was last seen running.
    running: Option<String>,
    /// The latest turn when it was last looked at. A short one may never be
    /// seen running.
    latest: Option<String>,
    /// A finished answer for a screen reader.
    answer: Option<String>,
    /// The conversation, `latest` and `running` when the connection ended, to
    /// say how a turn ended meanwhile.
    was: Option<(String, Option<String>, Option<String>)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            room: Cell::default(),
            rewrapped: Cell::default(),
            reading: None,
            asked_older: false,
            thread_id: None,
            visit: 0,
            newest: Gate::default(),
            older: Gate::default(),
            latest_activity: Gate::default(),
            past_activity: Gate::default(),
            remote: ask::Remote::default(),
            chat: None,
            failure: None,
            older_failure: None,
            activity: HashMap::new(),
            files: HashMap::new(),
            rows: vec![],
            open: HashSet::new(),
            away: false,
            answering: false,
            draft: ask::Draft::default(),
            kept: HashMap::new(),
            seen: HashMap::new(),
            diff: DiffState::new(vec![]),
            diff_for: String::new(),
            diff_differs: false,
            answered: HashSet::new(),
            sending: HashSet::new(),
            requests: HashMap::new(),
            refused: HashMap::new(),
            news: None,
            running: None,
            latest: None,
            answer: None,
            was: None,
        }
    }
}

impl State {
    /// Drop everything loaded from a server. Typed answers stay, and so does
    /// which request was about what, in case its outcome is still open.
    pub fn forget(&mut self) {
        let turns = (self.latest.clone(), self.running.clone());
        let was = self.thread_id.clone().map(|id| (id, turns.0, turns.1));
        self.show(None);
        self.was = was;
        self.sending.clear();
    }

    /// Change the subject. Replies about the previous one are ignored.
    fn show(&mut self, thread_id: Option<String>) {
        ask::set_aside(self);
        let was = self.was.take();
        let was = was.filter(|(id, ..)| Some(id) == thread_id.as_ref());
        let (latest, running) = was.map_or((None, None), |(_, latest, running)| (latest, running));
        for gate in [
            &mut self.newest,
            &mut self.older,
            &mut self.latest_activity,
            &mut self.past_activity,
            &mut self.remote.gate,
        ] {
            gate.reset();
        }
        *self = Self {
            thread_id,
            latest,
            running,
            visit: self.visit + 1,
            newest: self.newest.clone(),
            older: self.older.clone(),
            latest_activity: self.latest_activity.clone(),
            past_activity: self.past_activity.clone(),
            remote: ask::Remote::new(self.remote.gate.clone()),
            // A command can outlive a visit. Don't offer to send it twice.
            sending: std::mem::take(&mut self.sending),
            requests: std::mem::take(&mut self.requests),
            answered: std::mem::take(&mut self.answered),
            kept: std::mem::take(&mut self.kept),
            ..Self::default()
        };
    }

    /// Rebuild the list after its data changed.
    fn arrange(&mut self) {
        self.listen();
        self.rows = match &self.chat {
            Some(chat) => chat::rows(chat, &self.activity, &self.remote),
            None => vec![],
        };
    }

    pub fn take_answer(&mut self) -> Option<String> {
        self.answer.take()
    }

    /// This turn was just started from here, so say how it ends even if it's
    /// over before it's seen running.
    pub fn expect(&mut self, turn_id: String) {
        self.running = Some(turn_id);
    }

    /// Notice when a turn that was running has finished, to read its answer.
    fn listen(&mut self) {
        let Some(chat) = &self.chat else { return };
        let turn = &chat.thread.turn_id;
        let before = self.latest.replace(turn.clone());
        let new = before.as_ref().is_some_and(|before| before != turn);
        let place = |id: &Option<String>| {
            let id = id.as_ref()?;
            chat.turns.iter().position(|turn| turn.turn_id == *id)
        };
        // A queued message may have started right after.
        let first = place(&self.running).or_else(|| place(&before).map(|at| at + 1));
        let mut ends: Vec<String> = first
            .and_then(|first| chat.turns.get(first..))
            .into_iter()
            .flatten()
            .filter(|old| old.turn_id != *turn && old.status.activity() == Activity::Finished)
            .map(|old| ending(chat, &old.turn_id, &old.status))
            .collect();
        match chat.thread.status.activity() {
            Activity::Active => self.running = Some(turn.clone()),
            Activity::Finished => {
                if self.running.take().as_ref() == Some(turn) || new {
                    ends.push(ending(chat, turn, &chat.thread.status));
                }
            }
            // It can't be told whether it's over.
            Activity::Unknown if new => self.running = Some(turn.clone()),
            Activity::Unknown => {}
        }
        if !ends.is_empty() {
            self.answer = Some(ends.join("\n\n"));
        }
    }

    fn toggle(&mut self, key: &str) {
        if !self.open.remove(key) {
            self.open.insert(key.to_owned());
        }
    }
}

/// How a turn ended, in words to say aloud.
fn ending(chat: &Chat, turn: &str, status: &Open<Status>) -> String {
    let name = turns::agent(&chat.thread.agent);
    let answer = ui::visible(&chat.answer(turn));
    // Part of an answer mustn't pass for a finished one.
    let end = match status {
        Open::Known(Status::Failed) => Some("failed"),
        Open::Known(Status::Interrupted) => Some("was interrupted"),
        Open::Known(Status::Cancelled) => Some("was stopped"),
        _ if answer.is_empty() => Some("finished"),
        _ => None,
    };
    match end {
        Some(end) if answer.is_empty() => format!("{name} {end}."),
        Some(end) => format!("{name} {end}. Its answer so far: {answer}"),
        None => format!("{name}: {answer}"),
    }
}

/// A repeated command got its answer.
pub fn resumed(app: &mut App, item: &Prepared, value: &Value) {
    turns::resumed(app, item, value);
}

/// Something may have changed. Reload only what's visible or shared.
pub fn refresh(app: &mut App, hint: &Hint) {
    let state = &app.features.transcript;
    if state.thread_id.is_none() {
        return;
    }
    // Until the first page arrives, its project isn't known.
    let project = state.chat.as_ref().map(|c| c.thread.project_id.clone());
    if project.is_none_or(|project| hint.touches(project.as_deref())) {
        load::newest(app);
    }
}

/// The route or panel changed.
pub fn opened(app: &mut App) {
    let id = app.thread_id().map(str::to_owned);
    if app.features.transcript.thread_id == id {
        return;
    }
    let open = id.is_some();
    app.features.transcript.show(id);
    if open {
        load::newest(app);
    }
}

/// Follow a link with focus to where its table was written again.
pub fn follow_link(app: &mut App, tx: &mut Tx) {
    let state = &mut app.features.transcript;
    let left = state.rewrapped.get();
    state.rewrapped.set(left.saturating_sub(1));
    if let Some(path) = tx.focused_path() {
        let parts: Vec<_> = path.split('/').collect();
        let at = parts.iter().position(|part| part.starts_with("markdown-"));
        let link = at.and_then(|at| Some((parts[..=at].join("/"), tx.focused()?.to_owned())));
        state.reading = link;
    } else if left == 0 {
        state.reading = None;
    } else if let Some((answer, link)) = state.reading.take() {
        tx.focus_in_path(answer, link, true);
    }
}

/// The open conversation above the composer.
pub fn view(app: &App, k: &Kit, cx: &mut Cx<App>, _layer: &mut Vec<El>) -> El {
    let state = &app.features.transcript;
    let Some(chat) = &state.chat else {
        return match &state.failure {
            Some(failure) => missing(k, failure),
            None => col()
                .w_full()
                .h_full()
                .center()
                .child(ui::loading(k, "Loading conversation")),
        };
    };
    let now = u64::try_from(cx.unix_ms()).unwrap_or(0);
    ask::wake(state, chat, now, cx);

    let mut page = col()
        .w_full()
        .h_full()
        .children(turns::heading(app, chat, k));
    let failure = state.failure.as_ref();
    if let Some(failure) = failure.filter(|failure| !app.bannered(failure)) {
        page = page.child(strip("transcript-failure", ui::failure(k, failure)));
    }
    if let Some(news) = state.news {
        page = page.child(strip(
            "transcript-news",
            Callout::info()
                .wrap_anywhere()
                .description(news)
                .label(news)
                .trailing(turns::quiet(
                    k,
                    "transcript-news-close",
                    "Dismiss",
                    true,
                    |app, _| {
                        app.pass("transcript-news-close", "composer-text");
                        app.features.transcript.news = None;
                    },
                ))
                .build(k)
                .role("status"),
        ));
    }
    let key = format!("transcript-{}", chat.thread.thread_id);
    let room = cx.layout_with(&key, |[_, _, w, _]| {
        tables::room((w - 2.0 * SIDE).min(WIDTH))
    });
    let room = room.unwrap_or_else(|| tables::room(WIDTH));
    if state.room.replace(room) != room {
        state.rewrapped.set(3);
    }
    page.child(list(app, chat, k, now, key, room))
        .children(turns::bar(app, chat, k))
}

/// Keep docked content on the same column as the messages.
fn strip(key: &'static str, content: El) -> El {
    row()
        .key(key)
        .w_full()
        .justify_center()
        .px(24.0)
        .py(6.0)
        .child(col().w_full().max_w(WIDTH).child(content))
}

fn missing(k: &Kit, failure: &Failure) -> El {
    let body = if failure.is("not_found") {
        ui::empty(
            k,
            "This conversation isn’t here",
            "It may have been deleted, or it hasn’t reached this device yet.",
        )
        .h(80.0)
    } else {
        ui::failure(k, failure)
    };
    col()
        .w_full()
        .h_full()
        .center()
        .padding(24.0)
        .gap(12.0)
        .child(col().w_full().max_w(480.0).child(body))
        .child(ui::button(
            k,
            "transcript-reload",
            "Try again",
            ButtonVariant::Neutral,
            true,
            |app, _| {
                app.pass("transcript-reload", "composer-text");
                load::newest(app);
            },
        ))
}

fn list(app: &App, chat: &Chat, k: &Kit, now: u64, key: String, room: usize) -> El {
    let state = &app.features.transcript;
    let kit = k.clone();
    let rows = col()
        .key("rows")
        .w_full()
        .py(16.0)
        .growth(GrowthSpec::default())
        .virtual_rows(
            state.rows.len(),
            72.0,
            |app: &App, i| match app.features.transcript.rows.get(i) {
                Some(row) => row.key().into(),
                None => "".into(),
            },
            move |app: &App, i| draw(app, &kit, i, now, room),
        );
    let scroll = col()
        .key(key.clone())
        .w_full()
        .h_full()
        .role("log")
        .label("Conversation")
        // Read out whole when it's finished, not again with every word.
        .live_region(rune::LiveRegion::Off)
        .scroll(ScrollSpec::stick_bottom())
        .scroll_anchor()
        .on_near_top_if(NEAR_TOP, |app: &mut App, near| near && load::older(app))
        .on_scroll_tail_gap_if(120.0, |app: &mut App, away| {
            std::mem::replace(&mut app.features.transcript.away, away) != away
        })
        .child(rows);
    let mut body = col()
        .key("transcript-list")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(scroll);
    if state.away {
        body = body.child(jump(app, chat, k, key));
    }
    body
}

/// Leave the reader where they are, and offer the way back.
fn jump(app: &App, chat: &Chat, k: &Kit, key: String) -> El {
    let waiting = app
        .features
        .transcript
        .rows
        .iter()
        .any(|row| matches!(row, Row::Approval(_) | Row::Question));
    if waiting && app.features.transcript.answering {
        // It would cover the answer.
        return col().key("transcript-jump-place");
    }
    let label = if waiting && chat.active() {
        "Answer the request below"
    } else {
        "Jump to latest"
    };
    let button = Button::new(label)
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .on_press(move |app: &mut App, tx: &mut Tx| {
            tx.scroll_to_bottom(key.clone());
            if !tx.by_keys() {
                return;
            }
            // The button goes away at the end. Go on with the last turn's
            // actions, but never put anyone on the answer to a request.
            match app.features.transcript.rows.last() {
                Some(last @ Row::End(_)) => tx.focus_when_shown(last.key(), true),
                _ => app.say.push("At the latest messages.".into()),
            }
        })
        .build(k)
        .key("transcript-jump");
    row()
        .key("transcript-jump-place")
        .pin(Some(0.0), None, Some(0.0), Some(12.0))
        .justify_center()
        .wheel_passes_below()
        .child(button)
}

fn draw(app: &App, k: &Kit, i: usize, now: u64, room: usize) -> El {
    let state = &app.features.transcript;
    let (Some(chat), Some(row_kind)) = (&state.chat, state.rows.get(i)) else {
        return col();
    };
    let content = match row_kind {
        Row::Earlier => turns::earlier(state, k),
        Row::Item(id) => chat
            .item(id)
            .map_or_else(col, |item| message::view(app, chat, item, k, room)),
        Row::Activity(turn) => activity::view(app, chat, turn, k),
        Row::End(turn) => turns::end(app, chat, turn, k),
        Row::Branch => turns::branch(chat, k),
        Row::Approval(id) => ask::approval(app, chat, id, k, now),
        Row::Question => ask::question(app, chat, k, now),
        Row::Remote => ask::remote(app, chat, k),
    };
    let asks = matches!(row_kind, Row::Approval(_) | Row::Question);
    let content = if asks {
        col()
            .key(ASKING)
            .w_full()
            .child(content)
            .on_focus_within_change(|app: &mut App, within, _: &mut Tx| {
                app.features.transcript.answering = within
            })
    } else {
        content
    };
    let shell = row().w_full().justify_center().px(SIDE).pb(12.0).child(
        col()
            .w_full()
            .max_w(WIDTH)
            .shrink()
            .min_w(0.0)
            .child(content),
    );
    match row_kind {
        // Hold the first message still, not the button above it.
        Row::Earlier => shell.no_scroll_anchor(),
        _ => shell,
    }
}

impl State {
    /// Drop what was typed for the last server.
    pub fn leave(&mut self) {
        self.forget();
        self.was = None;
        self.requests.clear();
        self.answered.clear();
        self.kept.clear();
    }
}

/// Typed text that only this window holds.
pub fn unsaved(app: &App) -> Vec<String> {
    let unsent = ask::unsent(&app.features.transcript);
    unsent
        .then(|| "an answer you didn’t send".into())
        .into_iter()
        .collect()
}
