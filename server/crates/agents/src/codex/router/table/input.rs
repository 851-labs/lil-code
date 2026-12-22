//! Route by the client request ID or by the verified thread. Notifications
//! arriving before turn/start replies stay with that thread. The adapter
//! checks the acknowledged turn ID before surfacing text or running tools.
use super::{Call, Frame, ID_LIMIT, Login, Phase, Table, Token, identifier, invalid, request_id};
use crate::codex::requests;
use serde_json::Value;
use std::io::{self, ErrorKind};
use zeroize::Zeroizing;

impl Table {
    pub(in crate::codex::router) fn receive(
        &mut self,
        frame: Value,
        len: usize,
    ) -> io::Result<Option<Token>> {
        if self.failure.is_some() {
            return Err(super::closed());
        }
        let target = if let Some(method) = frame.get("method") {
            let method = identifier(method)?;
            if frame.get("result").is_some() || frame.get("error").is_some() {
                return Err(invalid());
            }
            self.notification(method, &frame)?
        } else {
            self.reply(&frame)?
        };
        let Some(token) = target else { return Ok(None) };
        let Some(slot) = self.slots.get_mut(&token) else {
            return Err(invalid());
        };
        if frame.get("method").is_some()
            && let Phase::Starting(start) = &mut slot.phase
        {
            start.observed = true;
        }
        // Never wait for a slow runtime from the physical reader. Cancel
        // its own turn first, or retire the group if the target is unclear.
        let Ok(inbox) = slot.bytes.clone().try_acquire_many_owned(len as u32) else {
            return Ok(Some(token));
        };
        let Ok(budget) = self.incoming.clone().try_acquire_many_owned(len as u32) else {
            return Ok(Some(token));
        };
        let incoming = Frame {
            value: frame,
            _budget: budget,
            _inbox: inbox,
        };
        Ok(slot.inbox.try_send(incoming).err().map(|_| token))
    }

    fn reply(&mut self, frame: &Value) -> io::Result<Option<Token>> {
        if frame.get("result").is_some() == frame.get("error").is_some() {
            return Err(invalid());
        }
        let id = request_id(&frame["id"])?;
        if let Some(n) = id.as_i64().filter(|n| *n < 0) {
            let token = n.unsigned_abs();
            let interrupt = self.interrupts.get_mut(&token).ok_or_else(invalid)?;
            if interrupt.acknowledged || !frame["result"].is_object() {
                return Err(invalid());
            }
            interrupt.acknowledged = true;
            if interrupt.terminal {
                self.interrupts.remove(&token);
            }
            return Ok(None);
        }
        let (token, call) = self.pending.remove(id).ok_or_else(invalid)?;
        // An abandoned call can never bind or deliver to a replacement
        // route. Account changes and failed identity checks still invalidate
        // the whole worker, even when their original caller has gone.
        if matches!(call, Call::Account) {
            // A failed RPC gives no evidence that the user signed out.
            self.account_read(frame.get("result").ok_or(ErrorKind::Other)?)?;
        }
        if !self.active(token) {
            return Ok(None);
        }
        if let Some(result) = frame.get("result") {
            match call {
                Call::Open => self.bind(token, identifier(&result["thread"]["id"])?, false)?,
                Call::Start => {
                    let slot = self.slots.get_mut(&token).ok_or_else(invalid)?;
                    let Phase::Starting(early) = &slot.phase else {
                        return Err(invalid());
                    };
                    let turn = identifier(&result["turn"]["id"])?;
                    for target in [result.get("threadId"), result["turn"].get("threadId")]
                        .into_iter()
                        .flatten()
                    {
                        if Some(identifier(target)?) != slot.thread.as_deref() {
                            return Err(invalid());
                        }
                    }
                    slot.phase = if early.completed.contains(turn) {
                        Phase::Ended
                    } else {
                        Phase::Running(turn.into())
                    };
                }
                Call::Account | Call::Other => {}
            }
        } else if matches!(call, Call::Start)
            && frame["error"]["code"] == -32602
            && frame["error"]["message"].is_string()
        {
            // Invalid params explicitly rejects this request. All other
            // start errors leave delivery uncertain, so retirement must
            // still stop the worker if no turn ID can be interrupted.
            let slot = self.slots.get_mut(&token).ok_or_else(invalid)?;
            if let Phase::Starting(start) = &slot.phase
                && !start.observed
            {
                slot.phase = Phase::Ended;
            }
        }
        Ok(Some(token))
    }

    // Stop all routes immediately if another chat discovers an account
    // change. Do not wait for the receiving runtime to poll its inbox.
    fn account_read(&mut self, result: &Value) -> io::Result<()> {
        let denied = ErrorKind::PermissionDenied;
        if result["requiresOpenaiAuth"] != true {
            return Err(denied.into());
        }
        match result["account"]["type"].as_str() {
            Some("apiKey") => self.check_account(Login::Key),
            Some("chatgpt") => {
                self.check_account(Login::Native)?;
                let user = match &result["userId"] {
                    Value::Null => None,
                    value => Some(Zeroizing::new(
                        identifier(value).map_err(|_| denied)?.to_owned(),
                    )),
                };
                if self.native_id.as_ref().is_some_and(|old| *old != user) {
                    return Err(denied.into());
                }
                self.native_id = Some(user);
                Ok(())
            }
            _ => Err(denied.into()),
        }
    }

    fn check_account(&mut self, mode: Login) -> io::Result<()> {
        if self.account.is_some_and(|old| old != mode) {
            return Err(ErrorKind::PermissionDenied.into());
        }
        self.account = Some(mode);
        Ok(())
    }

    fn notification(&mut self, method: &str, frame: &Value) -> io::Result<Option<Token>> {
        let params = &frame["params"];
        let request = frame.get("id").map(request_id).transpose()?;
        match method {
            "account/chatgptAuthTokens/refresh" => return Err(ErrorKind::PermissionDenied.into()),
            "account/updated" if request.is_none() => {
                match params.get("authMode") {
                    Some(Value::String(mode)) if mode == "chatgpt" => {
                        self.check_account(Login::Native)?
                    }
                    Some(Value::String(mode)) if matches!(mode.as_str(), "apikey" | "apiKey") => {
                        self.check_account(Login::Key)?
                    }
                    // During startup only, an unconfigured key store may
                    // report sign-out before the explicitly requested login.
                    Some(Value::Null) if self.account.is_none() => return Ok(self.initializer),
                    _ => return Err(ErrorKind::PermissionDenied.into()),
                }
                return Ok(None);
            }
            "account/login/completed" if request.is_none() => {
                let token = self.login.take().ok_or(ErrorKind::PermissionDenied)?;
                if params["success"] == true {
                    self.check_account(Login::Key)?;
                }
                return Ok(Some(token));
            }
            _ => {}
        }
        let thread = params.get("threadId").map(identifier).transpose()?;
        let owner = thread.and_then(|thread| self.owner(thread));
        if let Some(id) = request {
            if self.callbacks.contains_key(id) || self.callbacks.len() >= 2048 {
                return Err(invalid());
            }
            let refusal = requests::refuse(frame);
            if let Some(token) = owner
                && let Some(slot) = self.slots.get_mut(&token)
                && matches!(slot.phase, Phase::Starting(_) | Phase::Running(_))
            {
                // A replacement request cannot claim a queued answer after
                // withdrawing its predecessor on the same route.
                if slot.requests.len() >= 2048 || !slot.requests.insert(id.clone()) {
                    return Err(invalid());
                }
                self.callbacks.insert(id.clone(), (token, refusal));
                return Ok(Some(token));
            }
            // Never strand a provider request between turns or on an
            // unbound thread. Unknown methods get a generic RPC error.
            self.control(refusal)?;
            return Ok(None);
        }
        if method == "serverRequest/resolved" {
            let id = request_id(&params["requestId"])?;
            if self
                .callbacks
                .get(id)
                .is_some_and(|(target, _)| Some(*target) != owner)
            {
                return Err(invalid());
            }
            self.callbacks.remove(id);
        }
        let Some(thread) = thread else {
            if method.starts_with("item/")
                || method.starts_with("hook/")
                || method.starts_with("turn/")
            {
                return Err(invalid());
            }
            return Ok(None);
        };
        if method == "thread/closed" {
            if self.closed_threads.len() >= ID_LIMIT {
                return Err(invalid());
            }
            self.closed_threads.insert(thread.into());
        }
        let Some(token) = owner else {
            self.check_interrupt(thread, method, params)?;
            return Ok(None);
        };
        let slot = self.slots.get_mut(&token).ok_or_else(invalid)?;
        match method {
            "thread/closed" => slot.phase = Phase::Ended,
            "turn/completed" => {
                if !matches!(
                    params["turn"]["status"].as_str(),
                    Some("completed" | "interrupted" | "failed")
                ) {
                    return Err(invalid());
                }
                let turn = identifier(&params["turn"]["id"])?;
                match &mut slot.phase {
                    Phase::Starting(early) => {
                        if early.completed.len() >= 512 {
                            return Err(invalid());
                        }
                        early.completed.insert(turn.into());
                    }
                    Phase::Running(active) if active == turn => slot.phase = Phase::Ended,
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(Some(token))
    }

    fn check_interrupt(&mut self, thread: &str, method: &str, params: &Value) -> io::Result<()> {
        let Some((&token, interrupt)) = self
            .interrupts
            .iter_mut()
            .find(|(_, item)| item.thread == thread)
        else {
            return Ok(());
        };
        if method == "thread/closed"
            || (method == "turn/completed"
                && identifier(&params["turn"]["id"])? == interrupt.turn
                && matches!(
                    params["turn"]["status"].as_str(),
                    Some("completed" | "interrupted" | "failed")
                ))
        {
            interrupt.terminal = true;
            if interrupt.acknowledged {
                self.interrupts.remove(&token);
            }
        }
        Ok(())
    }
}
