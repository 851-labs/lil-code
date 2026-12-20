//! Only questions may request input through Codex's built-in callbacks.
//! File operations and commands must use our scoped dynamic tools.
mod questions;

#[cfg(test)]
mod tests;

use anyhow::{Result, ensure};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::collections::HashSet;

use super::{Peer, id};
use questions::question;

const QUESTION: &str = "item/tool/requestUserInput";

#[derive(Default)]
pub(super) struct Requests {
    pending: Option<Pending>,
    seen: HashSet<Value>,
}

struct Pending {
    id: Value,
    item: String,
    reply: BoxFuture<'static, Result<Value>>,
}

impl Requests {
    // Dynamic tools and ordinary questions share one provider request ID
    // space. A second callback must never consume a prior human answer.
    pub(super) fn register(&mut self, frame: &Value) -> Result<()> {
        let Some(request) = frame.get("id") else {
            return Ok(());
        };
        ensure!(
            id(request).is_ok() || request.is_i64() || request.is_u64(),
            "Invalid Codex request ID"
        );
        ensure!(
            self.seen.len() < 2048 && self.seen.insert(request.clone()),
            "Duplicate or excessive Codex requests"
        );
        ensure!(
            self.pending.is_none() || frame["method"] != "item/tool/call",
            "Overlapping Codex requests"
        );
        Ok(())
    }

    // A provider withdrawal wins a race with an answer. Keep each future
    // pinned across notifications until it resolves or is withdrawn.
    pub(super) async fn while_pending(&mut self, io: &mut Peer) -> Result<Option<Value>> {
        let Some(prompt) = &mut self.pending else {
            return Ok(None);
        };
        tokio::select! {
            biased;
            incoming = io.recv() => incoming.map(Some),
            answer = &mut prompt.reply => {
                io.send(json!({"id":prompt.id,"result":answer?})).await?;
                self.pending = None;
                Ok(None)
            }
        }
    }

    // Dropping the decision future withdraws the local request. A cached
    // answer must never authorize a replacement action sharing an item ID.
    fn invalidate(&mut self, item: &str) -> Option<Value> {
        if self.pending.as_ref()?.item != item {
            return None;
        }
        let stale = self.pending.take()?;
        Some(json!({"id":stale.id,"result":{"answers":{}}}))
    }

    pub(super) fn resolved(&mut self, request: &Value) {
        if self.pending.as_ref().is_some_and(|p| p.id == *request) {
            self.pending = None;
        }
    }

    /// Observe every update, including unknown methods, before dispatching a
    /// callback. Return true for a request, false for a notification.
    pub(super) async fn handle(
        &mut self,
        io: &mut Peer,
        frame: &Value,
        method: &str,
        current: bool,
    ) -> Result<bool> {
        let params = &frame["params"];
        if current
            && let Some(item) = item_id(method, params)?
            && let Some(decline) = self.invalidate(item)
            && method != "item/completed"
        {
            io.send(decline).await?;
        }
        let Some(request) = frame.get("id") else {
            return Ok(false);
        };
        if self.pending.is_none()
            && current
            && method == QUESTION
            && let Some(prompt) = question(io, request, params)
        {
            self.pending = Some(prompt);
        } else {
            io.send(refuse(frame)).await?;
        }
        Ok(true)
    }
}

pub(super) fn refuse(frame: &Value) -> Value {
    let id = &frame["id"];
    let result = match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => {
            json!({"decision":"decline"})
        }
        Some("item/permissions/requestApproval") => json!({"permissions":{},"scope":"turn"}),
        Some(QUESTION) => json!({"answers":{}}),
        Some("item/tool/call") => json!({"success":false,"contentItems":[]}),
        Some("mcpServer/elicitation/request") => {
            json!({"action":"decline","content":null,"_meta":null})
        }
        _ => return json!({"id":id,"error":{"code":-32601,"message":"Unsupported request"}}),
    };
    json!({"id":id,"result":result})
}

// A malformed replacement must not leave the previous question active.
fn item_id<'a>(method: &str, p: &'a Value) -> Result<Option<&'a str>> {
    let nested = p["item"].get("id").map(id).transpose()?;
    let direct = p.get("itemId").map(id).transpose()?;
    ensure!(
        nested.is_none() || direct.is_none() || nested == direct,
        "Ambiguous Codex item ID"
    );
    match method {
        "item/started" | "item/completed" => {
            ensure!(nested.is_some(), "Missing Codex item ID");
        }
        "item/fileChange/patchUpdated" => {
            ensure!(direct.is_some(), "Missing Codex patch ID");
        }
        _ => {}
    }
    Ok(nested.or(direct))
}
