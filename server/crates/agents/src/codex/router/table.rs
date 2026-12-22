//! The only shared mutable state. Never await with the table locked.
//! Client RPCs and provider callbacks occupy different ID namespaces.
mod input;

use super::{BUDGET, Frame, INBOX_BUDGET, ROUTES, Token, closed, invalid, wire::Packet};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::{self, ErrorKind},
    sync::Arc,
};
use tokio::sync::{Semaphore, mpsc, watch};
use zeroize::Zeroizing;

const ID_LIMIT: usize = 16384;

fn identifier(value: &Value) -> io::Result<&str> {
    super::super::id(value).map_err(|_| invalid())
}

fn request_id(value: &Value) -> io::Result<&Value> {
    if !value.is_i64() && !value.is_u64() {
        identifier(value)?;
    }
    Ok(value)
}

#[derive(Default)]
enum Phase {
    #[default]
    Preparing,
    Starting(PendingStart),
    Running(String),
    Ended,
}

#[derive(Default)]
struct PendingStart {
    // Any early activity makes it unsafe to treat even a validation error
    // as proof that the provider never began the turn.
    observed: bool,
    completed: HashSet<String>,
}

struct Slot {
    inbox: mpsc::Sender<Frame>,
    bytes: Arc<Semaphore>,
    requests: HashSet<Value>,
    thread: Option<String>,
    bound: bool,
    phase: Phase,
}

enum Call {
    Account,
    Open,
    Start,
    Other,
}

struct Interrupt {
    thread: String,
    turn: String,
    acknowledged: bool,
    terminal: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum Login {
    Key,
    Native,
}

pub(super) struct Table {
    pub(super) failure: Option<ErrorKind>,
    stop: watch::Sender<bool>,
    writer: mpsc::Sender<Packet>,
    outgoing: Arc<Semaphore>,
    incoming: Arc<Semaphore>,
    counter: Token,
    slots: HashMap<Token, Slot>,
    used: HashSet<Value>,
    // Tokens are never reused. Keep a canceled request's ID and kind until
    // its reply arrives, including the worker-wide account check. The same
    // ID_LIMIT that bounds used also bounds unanswered requests.
    pending: HashMap<Value, (Token, Call)>,
    callbacks: HashMap<Value, (Token, Value)>,
    interrupts: HashMap<Token, Interrupt>,
    closed_threads: HashSet<String>,
    initializer: Option<Token>,
    login: Option<Token>,
    account: Option<Login>,
    native_id: Option<Option<Zeroizing<String>>>,
}

impl Table {
    pub(super) fn new(
        writer: mpsc::Sender<Packet>,
        outgoing: Arc<Semaphore>,
        stop: watch::Sender<bool>,
    ) -> Self {
        Self {
            failure: None,
            stop,
            writer,
            outgoing,
            incoming: Arc::new(Semaphore::new(BUDGET)),
            counter: 0,
            slots: HashMap::new(),
            used: HashSet::new(),
            pending: HashMap::new(),
            callbacks: HashMap::new(),
            interrupts: HashMap::new(),
            closed_threads: HashSet::new(),
            initializer: None,
            login: None,
            account: None,
            native_id: None,
        }
    }

    pub(super) fn stop(&mut self, error: ErrorKind) {
        if self.failure.is_none() {
            self.failure = Some(error);
            self.slots.clear();
            self.pending.clear();
            self.native_id = None;
            self.callbacks.clear();
            self.interrupts.clear();
            self.stop.send_replace(true);
        }
    }

    pub(super) fn open(&mut self, inbox: mpsc::Sender<Frame>) -> io::Result<Token> {
        if self.failure.is_some() {
            return Err(closed());
        }
        if self.slots.len() + self.interrupts.len() >= ROUTES {
            return Err(ErrorKind::WouldBlock.into());
        }
        self.counter = self.counter.checked_add(1).ok_or_else(closed)?;
        self.slots.insert(
            self.counter,
            Slot {
                inbox,
                bytes: Arc::new(Semaphore::new(INBOX_BUDGET)),
                requests: HashSet::new(),
                thread: None,
                bound: false,
                phase: Phase::Preparing,
            },
        );
        Ok(self.counter)
    }

    pub(super) fn active(&self, token: Token) -> bool {
        self.slots.contains_key(&token)
    }

    pub(super) fn interrupting(&self, token: Token) -> bool {
        self.interrupts.contains_key(&token)
    }

    fn owner(&self, thread: &str) -> Option<Token> {
        self.slots
            .iter()
            .find_map(|(&key, slot)| (slot.thread.as_deref() == Some(thread)).then_some(key))
    }

    // A provisional route handles closure while thread/read verifies the
    // identity. Only an explicit bind allows the caller to send turn/start.
    pub(super) fn bind(&mut self, token: Token, thread: &str, verified: bool) -> io::Result<()> {
        if thread.is_empty()
            || thread.len() > 256
            || self.closed_threads.contains(thread)
            || self.interrupts.values().any(|c| c.thread == thread)
            || self.owner(thread).is_some_and(|owner| owner != token)
        {
            return Err(invalid());
        }
        let slot = self.slots.get_mut(&token).ok_or_else(closed)?;
        if !matches!(slot.phase, Phase::Preparing)
            || slot
                .thread
                .as_deref()
                .is_some_and(|existing| existing != thread)
        {
            return Err(invalid());
        }
        slot.thread = Some(thread.into());
        slot.bound |= verified;
        Ok(())
    }

    // Recheck a queued answer against the live callback immediately before
    // the writer sends it. A withdrawal may arrive while stdin is blocked.
    pub(super) fn claim_write(&mut self, token: Token, callback: Option<&Value>) -> bool {
        let Some(slot) = self.slots.get(&token) else {
            return false;
        };
        let Some(id) = callback else { return true };
        if !matches!(slot.phase, Phase::Running(_))
            || !self
                .callbacks
                .get(id)
                .is_some_and(|(owner, _)| *owner == token)
        {
            return false;
        }
        self.callbacks.remove(id);
        true
    }

    fn enqueue(&self, packet: Packet) -> io::Result<()> {
        self.writer.try_send(packet).map_err(|_| closed())
    }

    fn control(&self, value: Value) -> io::Result<()> {
        self.enqueue(Packet::new(&value, &self.outgoing, None)?)
    }

    pub(super) fn send(&mut self, token: Token, frame: &Value, packet: Packet) -> io::Result<()> {
        if !self.active(token) {
            return Err(closed());
        }
        if frame.get("method").is_none() {
            let id = request_id(&frame["id"])?;
            if !self
                .callbacks
                .get(id)
                .is_some_and(|(owner, _)| *owner == token)
                || frame.get("result").is_some() == frame.get("error").is_some()
            {
                return Err(invalid());
            }
            return self.enqueue(packet);
        }
        let method = identifier(&frame["method"])?;
        if method == "initialized" && frame.get("id").is_none() && self.initializer == Some(token) {
            return self.enqueue(packet);
        }
        let id = request_id(&frame["id"])?;
        // Negative IDs are reserved for transport-owned interrupts.
        if id.as_i64().is_some_and(|i| i < 0)
            || self.used.len() >= ID_LIMIT
            || self.used.contains(id)
        {
            return Err(invalid());
        }
        let params = &frame["params"];
        let lookup = || identifier(&params["threadId"]);
        let call = match method {
            "initialize" if self.initializer.is_none() => {
                self.initializer = Some(token);
                Call::Other
            }
            "account/login/start"
                if self.initializer == Some(token)
                    && self.account.is_none()
                    && self.login.is_none() =>
            {
                self.login = Some(token);
                Call::Other
            }
            "account/read" => Call::Account,
            "config/read" | "model/list" => Call::Other,
            "thread/start" => Call::Open,
            "thread/resume" | "thread/settings/update" | "thread/read" => {
                self.bind(token, lookup()?, false)?;
                if method == "thread/resume" {
                    Call::Open
                } else {
                    Call::Other
                }
            }
            "turn/start" | "turn/steer" => {
                let slot = self.slots.get_mut(&token).ok_or_else(closed)?;
                if !slot.bound || slot.thread.as_deref() != Some(lookup()?) {
                    return Err(invalid());
                }
                match (&slot.phase, method) {
                    (Phase::Preparing, "turn/start") => {
                        slot.phase = Phase::Starting(PendingStart::default());
                        Call::Start
                    }
                    (Phase::Running(turn), "turn/steer")
                        if params["expectedTurnId"] == turn.as_str() =>
                    {
                        Call::Other
                    }
                    _ => return Err(invalid()),
                }
            }
            _ => return Err(invalid()),
        };
        self.used.insert(id.clone());
        self.pending.insert(id.clone(), (token, call));
        self.enqueue(packet)
    }

    // Remove all local rights before writing an interrupt. A canceled
    // request may never be answered by a replacement route, even if that
    // route reopens the same conversation.
    pub(super) fn retire(&mut self, token: Token, finished: bool) -> io::Result<bool> {
        let Some(slot) = self.slots.remove(&token) else {
            return Ok(false);
        };
        // The one handshake route owns process-wide login state. Ordinary
        // preparation cannot have submitted a prompt: send switches to
        // Starting before it queues turn/start for the physical writer.
        if self.initializer == Some(token)
            && (!finished
                || self.account.is_none()
                || self.login.is_some()
                || self.pending.values().any(|(owner, _)| *owner == token))
        {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        let mut interrupt = false;
        match slot.phase {
            Phase::Preparing | Phase::Ended => {}
            Phase::Starting(_) => return Err(ErrorKind::ConnectionAborted.into()),
            Phase::Running(turn) => {
                let thread = slot.thread.ok_or_else(invalid)?;
                self.control(json!({"id":-(token as i64),"method":"turn/interrupt",
                    "params":{"threadId":thread,"turnId":turn}}))?;
                self.interrupts.insert(
                    token,
                    Interrupt {
                        thread,
                        turn,
                        acknowledged: false,
                        terminal: false,
                    },
                );
                interrupt = true;
            }
        }
        let mut declined = Vec::new();
        self.callbacks.retain(|_, (owner, decline)| {
            if *owner != token {
                return true;
            }
            declined.push(decline.take());
            false
        });
        for decline in declined {
            self.control(decline)?;
        }
        Ok(interrupt)
    }
}
