//! Keep native bindings until process exit, including while a conversation
//! is idle. There are at most four members and one handshake. A linear lookup
//! avoids separate, potentially inconsistent routing indexes.

use super::{CHATS, Frame, INBOX_BYTES, Packet, TOTAL_BYTES, Token, closed, invalid};
use crate::acp::{rpc::decision, session_id, validate_id};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, ErrorKind},
    sync::Arc,
};
use tokio::sync::{Semaphore, mpsc, watch};

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Initialize,
    New,
    Restore,
    Ready,
    Prompt,
    Done,
    Failed,
}

struct Pending {
    wire: u64,
    local: u32,
    written: bool,
}

struct Slot {
    thread: String,
    session: Option<String>,
    token: Token,
    phase: Phase,
    pending: Option<Pending>,
    inbox: Option<mpsc::Sender<Frame>>,
    budget: Arc<Semaphore>,
}

impl Slot {
    fn live(&self) -> bool {
        self.phase == Phase::Prompt && self.pending.as_ref().is_some_and(|p| p.written)
    }

    fn matches(&self, params: &Value) -> bool {
        match (self.session.as_deref(), params.get("sessionId")) {
            (None, None) => true,
            (Some(expected), Some(id)) => id == expected,
            _ => false,
        }
    }

    fn completed(&self, result: &Value) -> io::Result<Phase> {
        if result.get("sessionId").is_some() && !self.matches(result) {
            return Err(invalid());
        }
        match self.phase {
            Phase::Initialize if result["protocolVersion"] == 1 => Ok(Phase::Done),
            Phase::Restore | Phase::Ready => Ok(Phase::Ready),
            Phase::Prompt => match result["stopReason"].as_str() {
                Some("end_turn" | "cancelled" | "max_tokens" | "max_turn_requests" | "refusal") => {
                    Ok(Phase::Done)
                }
                _ => Err(invalid()),
            },
            _ => Err(invalid()),
        }
    }

    fn deliver(&self, value: Value, size: usize, global: &Arc<Semaphore>) -> Option<Token> {
        let inbox = self.inbox.as_ref()?;
        let Ok(size) = u32::try_from(size) else {
            return Some(self.token);
        };
        let Ok(_inbox) = self.budget.clone().try_acquire_many_owned(size) else {
            return Some(self.token);
        };
        let Ok(_global) = global.clone().try_acquire_many_owned(size) else {
            return Some(self.token);
        };
        inbox
            .try_send(Frame {
                value,
                _global,
                _inbox,
            })
            .err()
            .map(|_| self.token)
    }
}

pub(super) struct Table {
    pub(super) failure: Option<ErrorKind>,
    stop: watch::Sender<bool>,
    writer: mpsc::Sender<Packet>,
    outgoing: Arc<Semaphore>,
    incoming: Arc<Semaphore>,
    sequence: Token,
    slots: Vec<Slot>,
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
            incoming: Arc::new(Semaphore::new(TOTAL_BYTES)),
            sequence: 0,
            slots: Vec::new(),
        }
    }

    pub(super) fn stop(&mut self, error: ErrorKind) {
        if self.failure.is_none() {
            self.failure = Some(error);
            self.slots.clear();
            self.stop.send_replace(true);
        }
    }

    pub(super) fn next(&mut self) -> io::Result<Token> {
        if self.failure.is_some() {
            return Err(closed());
        }
        self.sequence = self.sequence.checked_add(1).ok_or_else(closed)?;
        Ok(self.sequence)
    }

    pub(super) fn open(
        &mut self,
        thread: &str,
        saved: Option<&str>,
        inbox: mpsc::Sender<Frame>,
    ) -> Result<Token> {
        let token = self.next()?;
        let phase = if thread.is_empty() {
            ensure!(
                self.slots.is_empty() && saved.is_none(),
                "invalid_acp_handshake"
            );
            Phase::Initialize
        } else {
            ensure!(
                self.slots.first().is_some_and(|s| s.phase == Phase::Done),
                "missing_acp_handshake"
            );
            if let Some(slot) = self.slots.iter_mut().find(|s| s.thread == thread) {
                ensure!(slot.inbox.is_none() && slot.pending.is_none(), "busy");
                ensure!(
                    slot.phase != Phase::Failed && saved == slot.session.as_deref(),
                    "resume_unavailable"
                );
                slot.token = token;
                slot.inbox = Some(inbox);
                slot.budget = Arc::new(Semaphore::new(INBOX_BYTES));
                if slot.phase == Phase::Done {
                    slot.phase = Phase::Ready;
                }
                return Ok(token);
            }
            ensure!(self.slots.len() <= CHATS, "busy");
            if let Some(id) = saved {
                validate_id(id)?;
                ensure!(!self.has_session(id), "resume_unavailable");
                Phase::Restore
            } else {
                Phase::New
            }
        };
        self.slots.push(Slot {
            thread: thread.to_owned(),
            session: saved.map(str::to_owned),
            token,
            phase,
            pending: None,
            inbox: Some(inbox),
            budget: Arc::new(Semaphore::new(INBOX_BYTES)),
        });
        Ok(token)
    }

    fn has_session(&self, id: &str) -> bool {
        self.slots.iter().any(|s| s.session.as_deref() == Some(id))
    }

    pub(super) fn active(&self, token: Token) -> bool {
        self.slots
            .iter()
            .any(|s| s.token == token && s.inbox.is_some())
    }

    pub(super) fn draining(&self, token: Token) -> bool {
        self.slots
            .iter()
            .any(|s| s.token == token && s.inbox.is_none() && s.live())
    }

    pub(super) fn send(
        &mut self,
        token: Token,
        value: &Value,
        local: u32,
        wire: u64,
        packet: Packet,
    ) -> io::Result<()> {
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.token == token && s.inbox.is_some())
            .ok_or_else(closed)?;
        if slot.pending.is_some()
            || value["jsonrpc"] != "2.0"
            || value.get("result").is_some()
            || value.get("error").is_some()
        {
            return Err(invalid());
        }
        let params = &value["params"];
        if !params.is_object()
            || !slot.matches(params)
            || params
                .get("mcpServers")
                .is_some_and(|v| v.as_array().is_none_or(|list| !list.is_empty()))
        {
            return Err(invalid());
        }
        let phase = match (slot.phase, value["method"].as_str()) {
            (Phase::Initialize, Some("initialize"))
            | (Phase::New, Some("session/new"))
            | (Phase::Restore, Some("session/resume" | "session/load"))
            | (Phase::Ready, Some("session/set_config_option")) => slot.phase,
            (Phase::Ready, Some("session/prompt")) => Phase::Prompt,
            _ => return Err(invalid()),
        };
        self.writer.try_send(packet).map_err(|_| closed())?;
        slot.phase = phase;
        slot.pending = Some(Pending {
            wire,
            local,
            written: false,
        });
        Ok(())
    }

    // A cancelled request still in the queue must never reach the agent.
    pub(super) fn claim_write(&mut self, token: Token) -> bool {
        let Some(call) = self
            .slots
            .iter_mut()
            .find(|s| s.token == token && s.inbox.is_some())
            .and_then(|s| s.pending.as_mut())
        else {
            return false;
        };
        !std::mem::replace(&mut call.written, true)
    }

    fn control(&self, value: Value) -> io::Result<()> {
        let packet = Packet::new(&value, &self.outgoing, None)?;
        self.writer.try_send(packet).map_err(|_| closed())
    }

    pub(super) fn retire(&mut self, token: Token) -> io::Result<bool> {
        let Some(slot) = self.slots.iter_mut().find(|s| s.token == token) else {
            return Ok(false);
        };
        if slot.inbox.take().is_none() {
            return Ok(false);
        }
        // Written setup calls still own their reply. Consume it without a
        // sink and keep its ID reserved so a sibling can never inherit it.
        if slot.pending.as_ref().is_some_and(|p| !p.written) {
            slot.pending = None;
            if slot.phase == Phase::Prompt {
                slot.phase = Phase::Ready;
            }
        }
        if !slot.live() {
            return Ok(false);
        }
        let cancel =
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":slot.session}});
        self.control(cancel)?;
        Ok(true)
    }

    pub(super) fn receive(&mut self, mut value: Value, size: usize) -> io::Result<Option<Token>> {
        if self.failure.is_some() {
            return Err(closed());
        }
        if value["jsonrpc"] != "2.0" {
            return Err(invalid());
        }
        let slot = if let Some(method) = value.get("method") {
            let method = method.as_str().ok_or_else(invalid)?;
            if value.get("result").is_some() || value.get("error").is_some() {
                return Err(invalid());
            }
            if let Some(id) = value.get("id") {
                if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 512)) {
                    return Err(invalid());
                }
                self.control(if method == "session/request_permission" {
                    decision(id, None)
                } else {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
                })?;
                return Ok(None);
            }
            if method != "session/update" {
                return Ok(None);
            }
            let id = value["params"]["sessionId"].as_str().ok_or_else(invalid)?;
            let Some(slot) = self
                .slots
                .iter()
                .find(|s| s.live() && s.session.as_deref() == Some(id))
            else {
                return Ok(None);
            };
            slot
        } else {
            let index = self.reply(&mut value)?;
            &self.slots[index]
        };
        Ok(slot.deliver(value, size, &self.incoming))
    }

    fn reply(&mut self, value: &mut Value) -> io::Result<usize> {
        let wire = value["id"].as_u64().ok_or_else(invalid)?;
        let index = self
            .slots
            .iter()
            .position(|s| {
                s.pending
                    .as_ref()
                    .is_some_and(|p| p.written && p.wire == wire)
            })
            .ok_or_else(invalid)?;
        let slot = &self.slots[index];
        let (phase, assigned) = match (value.get("result"), value.get("error")) {
            (Some(result), None) if slot.phase == Phase::New => {
                let id = session_id(None, result).map_err(|_| invalid())?;
                if self.has_session(id) {
                    return Err(invalid());
                }
                (Phase::Ready, Some(id.to_owned()))
            }
            (Some(result), None) if result.is_object() => (slot.completed(result)?, None),
            (None, Some(error)) if error["code"].is_i64() => (Phase::Failed, None),
            _ => return Err(invalid()),
        };
        let slot = &mut self.slots[index];
        if let Some(id) = assigned {
            slot.session = Some(id);
        }
        slot.phase = phase;
        value["id"] = Value::from(slot.pending.take().ok_or_else(invalid)?.local);
        Ok(index)
    }
}
