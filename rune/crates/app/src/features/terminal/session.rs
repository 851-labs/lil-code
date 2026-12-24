//! One attached terminal: reading its output, sending input in order and
//! keeping its size right.

use super::screen::{Screen, Size};
use crate::App;
use base64::{Engine, engine::general_purpose::STANDARD};
use lil_rune_core::{
    Failure, fresh_id,
    protocol::{
        Ack, ReadTerminal, ResizeTerminal, TerminalInput,
        methods::{TERMINAL_INPUT, TERMINAL_READ, TERMINAL_RESIZE},
    },
};
use serde::Deserialize;
use std::time::Duration;
use tokio::task::AbortHandle;
use zeroize::Zeroizing;

/// The most one `terminal.input` accepts.
const INPUT: usize = 16 * 1024;
/// The most that may wait to be sent. A larger paste is refused whole.
pub const WAITING: usize = 1024 * 1024;
const FAST: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_millis(500);
/// Between attempts while the server can't be reached.
const RETRY: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(120);

/// A terminal as the server describes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shell {
    pub terminal_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub columns: u16,
    pub rows: u16,
    pub running: bool,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub exit_signal: Option<i64>,
    pub cursor: u64,
}

impl Shell {
    pub fn size(&self) -> Size {
        Size {
            columns: self.columns,
            rows: self.rows,
        }
    }
}

#[derive(Deserialize)]
pub struct Shells {
    pub terminals: Vec<Shell>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Output {
    terminal: Shell,
    start_cursor: u64,
    next_cursor: u64,
    truncated: bool,
    data_base64: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gap {
    /// The history before we attached was already dropped.
    Before,
    /// Output came faster than we read it.
    Skipped,
}

/// Input whose outcome isn't known. Nothing more is sent until the person
/// decides, because typing again could repeat a command.
pub struct Held {
    request_id: String,
    bytes: Zeroizing<Vec<u8>>,
    pub failure: Option<Failure>,
}

#[derive(Default)]
struct Resize {
    timer: Option<AbortHandle>,
    busy: bool,
    /// Bumped when the size changes, so an older read can't put it back.
    stamp: u64,
    /// The last result was unclear. Read the real size before trying again.
    unclear: bool,
    /// A size the server turned down. Don't ask for it again.
    refused: Option<Size>,
    failures: u8,
}

pub struct Session {
    pub shell: Shell,
    pub screen: Screen,
    cursor: u64,
    pub loaded: bool,
    pub gap: Option<Gap>,
    /// Reading stopped for this reason.
    pub failure: Option<Failure>,
    /// Reading will try again by itself.
    pub retrying: bool,
    reading: bool,
    again: bool,
    delay: Duration,
    timer: Option<AbortHandle>,
    queue: Zeroizing<Vec<u8>>,
    sending: bool,
    pub held: Option<Held>,
    pub input_failure: Option<Failure>,
    resize: Resize,
    /// Let programs read answers to their terminal queries.
    pub answers: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        for timer in [self.timer.take(), self.resize.timer.take()]
            .into_iter()
            .flatten()
        {
            timer.abort();
        }
    }
}

impl Session {
    /// Something typed that the server hasn't said it took.
    pub fn unanswered(&self) -> bool {
        self.sending || self.held.is_some() || !self.queue.is_empty()
    }

    pub fn new(shell: Shell) -> Self {
        Self {
            // Replay at the size the output was made for.
            screen: Screen::new(shell.size()),
            shell,
            cursor: 0,
            loaded: false,
            gap: None,
            failure: None,
            retrying: false,
            reading: false,
            again: false,
            delay: FAST,
            timer: None,
            queue: Zeroizing::default(),
            sending: false,
            held: None,
            input_failure: None,
            resize: Resize::default(),
            answers: false,
        }
    }

    /// The program ended and everything it wrote is on screen.
    fn drained(&self) -> bool {
        self.loaded && !self.shell.running && self.cursor >= self.shell.cursor
    }

    /// Whether input is still waiting for an answer.
    #[cfg(test)]
    pub fn busy(&self) -> bool {
        self.sending
    }

    /// Why the size on screen may not match the program's.
    pub fn resize_failed(&self) -> bool {
        self.resize.refused.is_some() && self.shell.running
    }
}

fn session<'a>(app: &'a mut App, id: &str) -> Option<&'a mut Session> {
    app.features.terminal.sessions.get_mut(id)
}

// Output

/// Read soon. The person did something or the terminal came into view.
pub fn wake(app: &mut App, id: &str) {
    if let Some(session) = session(app, id) {
        session.delay = FAST;
        if session.reading {
            session.again = true;
            return;
        }
    }
    read(app, id);
}

/// Read once if this terminal is on screen, then plan the next read.
fn read(app: &mut App, id: &str) {
    if !super::showing(app, id) {
        return;
    }
    let Some(session) = session(app, id) else {
        return;
    };
    if let Some(timer) = session.timer.take() {
        timer.abort();
    }
    let stopped = session.failure.is_some() && !session.retrying;
    if session.reading || stopped || session.drained() {
        return;
    }
    session.reading = true;
    session.again = false;
    let (cursor, stamp) = (session.cursor, session.resize.stamp);
    let project = session.shell.project_id.clone();
    let input = ReadTerminal {
        terminal_id: id.into(),
        cursor,
        limit: None,
    };
    let id = id.to_owned();
    app.load(
        TERMINAL_READ,
        input,
        Some(&project),
        move |app, result: Result<Output, _>| received(app, &id, cursor, stamp, result),
    );
}

fn received(app: &mut App, id: &str, asked: u64, stamp: u64, result: Result<Output, Failure>) {
    let Some(session) = session(app, id) else {
        return;
    };
    session.reading = false;
    if session.cursor != asked {
        // Someone started over while this was on its way.
        return read(app, id);
    }
    let output = match result {
        Ok(output) => output,
        Err(failure) if failure.is("not_found") => return super::gone(app, id),
        Err(failure) => {
            use lil_rune_core::Recovery::{Confirm, Reconnect};
            // A read changes nothing, so trying again is always safe.
            session.retrying = matches!(failure.recovery(), Confirm | Reconnect);
            session.failure = Some(failure);
            if session.retrying {
                later(app, id, RETRY);
            }
            return;
        }
    };
    let bytes = STANDARD.decode(&output.data_base64).unwrap_or_default();
    let whole = output.start_cursor >= asked
        && output.start_cursor.checked_add(bytes.len() as u64) == Some(output.next_cursor)
        && output.next_cursor <= output.terminal.cursor
        && (output.start_cursor == asked || output.truncated);
    if !whole {
        // Guessing here would show text the program never wrote.
        session.retrying = false;
        session.failure = Some(Failure::Unreadable);
        return;
    }
    (session.failure, session.retrying) = (None, false);
    let attached = std::mem::replace(&mut session.loaded, true);
    if output.start_cursor > asked {
        session.gap = Some(if attached { Gap::Skipped } else { Gap::Before });
        session.screen.skip();
    }
    let answer = session.answers && attached && output.terminal.running;
    let answers = if bytes.is_empty() {
        session.screen.release();
        vec![]
    } else {
        session.screen.feed(&bytes, answer)
    };
    session.cursor = output.next_cursor;
    let behind = session.cursor < output.terminal.cursor;
    let ended = session.shell.running && !output.terminal.running;
    if session.resize.stamp == stamp && !session.resize.busy {
        // The size as of a read that began after any resize is the real one.
        session.resize.unclear = false;
        session.shell = output.terminal;
        let live = behind || session.shell.running;
        if live && session.screen.size() != session.shell.size() {
            session.screen.resize(session.shell.size());
        }
    } else {
        let size = session.shell.size();
        session.shell = output.terminal;
        (session.shell.columns, session.shell.rows) = (size.columns, size.rows);
    }
    session.delay = if bytes.is_empty() {
        (session.delay * 2).min(IDLE)
    } else {
        FAST
    };
    if session.screen.holding() {
        session.delay = session.delay.min(Duration::from_millis(80));
    }
    let (delay, again) = (session.delay, std::mem::take(&mut session.again));
    if !behind && !session.shell.running {
        // Nobody is listening, so don't show a place to type.
        session.screen.feed(b"\x1b[?25l", false);
    }
    if ended {
        // Whatever was waiting has nobody left to read it.
        session.queue = Zeroizing::default();
        super::list(app);
    }
    if !answers.is_empty() {
        send(app, id, &answers);
    }
    resize(app, id);
    if behind || again {
        read(app, id);
    } else {
        later(app, id, delay);
    }
}

fn later(app: &mut App, id: &str, delay: Duration) {
    let run = app.features.terminal.run;
    let next = id.to_owned();
    let timer = app.link.run(
        async move { tokio::time::sleep(delay).await },
        move |app: &mut App, ()| {
            // The timer can outlive the connection it was set for.
            if app.features.terminal.run == run {
                read(app, &next);
            }
        },
    );
    if let Some(session) = session(app, id)
        && let Some(old) = session.timer.replace(timer)
    {
        old.abort();
    }
}

/// Start over from the oldest output the server still has.
pub fn reload(app: &mut App, id: &str) {
    if let Some(session) = session(app, id) {
        session.screen.reset();
        session.cursor = 0;
        session.loaded = false;
        session.gap = None;
        (session.failure, session.retrying) = (None, false);
    }
    wake(app, id);
}

// Input

/// Queue bytes in the order they were typed.
pub fn send(app: &mut App, id: &str, bytes: &[u8]) {
    let Some(session) = session(app, id) else {
        return;
    };
    if bytes.is_empty() || !session.shell.running || session.held.is_some() {
        return;
    }
    if session.queue.len() + bytes.len() > WAITING {
        app.notify("That’s too much to send at once. Nothing from it was sent.");
        return;
    }
    // Growing in place could leave a copy of earlier keystrokes behind.
    if session.queue.capacity() < session.queue.len() + bytes.len() {
        let room = (session.queue.len() + bytes.len())
            .next_power_of_two()
            .max(256);
        let mut larger = Zeroizing::new(Vec::with_capacity(room));
        larger.extend_from_slice(&session.queue);
        session.queue = larger;
    }
    session.queue.extend_from_slice(bytes);
    session.input_failure = None;
    session.screen.latest();
    flush(app, id);
}

/// Send what has accumulated, one request at a time.
fn flush(app: &mut App, id: &str) {
    let Some(session) = session(app, id) else {
        return;
    };
    if session.sending || session.held.is_some() || session.queue.is_empty() {
        return;
    }
    let count = session.queue.len().min(INPUT);
    let bytes = Zeroizing::new(session.queue[..count].to_vec());
    session.queue = Zeroizing::new(session.queue[count..].to_vec());
    dispatch(app, id, fresh_id(), bytes, false);
}

fn dispatch(app: &mut App, id: &str, request_id: String, bytes: Zeroizing<Vec<u8>>, again: bool) {
    let Some(session) = session(app, id) else {
        return;
    };
    session.sending = true;
    let project = session.shell.project_id.clone();
    let input = TerminalInput {
        request_id: request_id.clone(),
        terminal_id: id.into(),
        data_base64: STANDARD.encode(&*bytes),
    };
    let id = id.to_owned();
    app.send(
        TERMINAL_INPUT,
        input,
        Some(&project),
        "Send terminal input",
        move |app, result: Result<Ack, _>| sent(app, &id, request_id, bytes, again, result),
    );
}

fn sent(
    app: &mut App,
    id: &str,
    request_id: String,
    bytes: Zeroizing<Vec<u8>>,
    again: bool,
    result: Result<Ack, Failure>,
) {
    // The question belongs beside the output that answers it, and the shared
    // recovery list must not keep keystrokes.
    app.dismiss(&request_id);
    let Some(session) = session(app, id) else {
        return;
    };
    session.sending = false;
    match result {
        Ok(_) => {
            wake(app, id);
            flush(app, id);
        }
        Err(failure) if failure.is("terminal_busy") => {
            // Definitely refused. Put it back in front and let the program catch up.
            let mut queue = Zeroizing::new(Vec::with_capacity(bytes.len() + session.queue.len()));
            queue.extend_from_slice(&bytes);
            queue.extend_from_slice(&session.queue);
            session.queue = queue;
            let run = app.features.terminal.run;
            let next = id.to_owned();
            app.link.run(
                async { tokio::time::sleep(Duration::from_millis(60)).await },
                move |app: &mut App, ()| {
                    if app.features.terminal.run == run {
                        flush(app, &next);
                    }
                },
            );
            wake(app, id);
        }
        // A repeat that wasn't answered says nothing about the first try.
        Err(failure) if failure.uncertain() || (again && !failure.answers_command()) => {
            session.held = Some(Held {
                request_id,
                bytes,
                failure: Some(failure),
            });
            wake(app, id);
        }
        Err(failure) => {
            session.queue = Zeroizing::default();
            let ended = failure.is("terminal_exited");
            if !ended {
                session.input_failure = Some(failure);
            }
            wake(app, id);
        }
    }
}

/// Send the very same request again. The server answers it from its receipt
/// if the first one arrived, so the input can't run twice.
pub fn resend(app: &mut App, id: &str) {
    let Some(session) = session(app, id) else {
        return;
    };
    if session.sending {
        return;
    }
    if let Some(held) = session.held.take() {
        dispatch(app, id, held.request_id, held.bytes, true);
        app.focus = Some(format!("term-screen-{id}"));
    }
}

/// Forget the unclear input and everything typed after it.
pub fn discard(app: &mut App, id: &str) {
    if let Some(session) = session(app, id) {
        session.held = None;
        session.queue = Zeroizing::default();
    }
    app.focus = Some(format!("term-screen-{id}"));
    wake(app, id);
}

// Size

/// Match the program's window to the grid once the panel stops moving.
pub fn resize(app: &mut App, id: &str) {
    let Some(size) = app
        .features
        .terminal
        .size
        .filter(|_| super::showing(app, id))
    else {
        return;
    };
    let run = app.features.terminal.run;
    let link = app.link.clone();
    let Some(session) = session(app, id) else {
        return;
    };
    if session.drained() {
        session.screen.wrap(size);
    }
    let state = &mut session.resize;
    if state.refused.is_some_and(|refused| refused != size) {
        (state.refused, state.failures) = (None, 0);
    }
    let settled = session.shell.size() == size || state.refused == Some(size);
    if !session.shell.running || !session.loaded || state.busy || state.unclear || settled {
        return;
    }
    let next = id.to_owned();
    let timer = link.run(
        async { tokio::time::sleep(SETTLE).await },
        move |app: &mut App, ()| {
            if app.features.terminal.run == run {
                apply(app, &next, size);
            }
        },
    );
    if let Some(old) = state.timer.replace(timer) {
        old.abort();
    }
}

fn apply(app: &mut App, id: &str, size: Size) {
    if app.features.terminal.size != Some(size) {
        return resize(app, id);
    }
    let Some(session) = session(app, id) else {
        return;
    };
    if session.resize.busy || session.resize.unclear || session.shell.size() == size {
        return;
    }
    session.resize.busy = true;
    session.resize.stamp += 1;
    let project = session.shell.project_id.clone();
    let request_id = fresh_id();
    let input = ResizeTerminal {
        request_id: request_id.clone(),
        terminal_id: id.into(),
        columns: size.columns,
        rows: size.rows,
    };
    let id = id.to_owned();
    app.send(
        TERMINAL_RESIZE,
        input,
        Some(&project),
        "Resize terminal",
        move |app, result: Result<Ack, _>| resized(app, &id, &request_id, size, result),
    );
}

fn resized(app: &mut App, id: &str, request_id: &str, size: Size, result: Result<Ack, Failure>) {
    // Reading the terminal settles an unclear resize, so nobody has to.
    app.dismiss(request_id);
    let Some(session) = session(app, id) else {
        return;
    };
    let state = &mut session.resize;
    state.busy = false;
    state.stamp += 1;
    match result {
        Ok(_) => {
            (state.failures, state.refused) = (0, None);
            (session.shell.columns, session.shell.rows) = (size.columns, size.rows);
            session.screen.resize(size);
        }
        Err(failure) if failure.is("terminal_exited") => {}
        Err(failure) => {
            state.unclear = failure.uncertain();
            state.failures += 1;
            if !state.unclear || state.failures >= 3 {
                state.refused = Some(size);
            }
        }
    }
    wake(app, id);
    resize(app, id);
}

/// The person asked to try the refused size again.
pub fn retry_resize(app: &mut App, id: &str) {
    app.pass("term-resize", format!("term-screen-{id}"));
    if let Some(session) = session(app, id) {
        (session.resize.refused, session.resize.failures) = (None, 0);
    }
    resize(app, id);
}
