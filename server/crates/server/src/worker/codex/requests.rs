//! Route provider callbacks. A turn can have one live human decision at a
//! time, and every approval consumes a single, matching item preview.
mod approvals;
mod questions;

#[cfg(test)]
mod tests;

use anyhow::{Result, ensure};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use super::{MAX_PENDING, Peer, Task, id};
use approvals::{action, valid_paths};
use questions::question;

const QUESTION: &str = "item/tool/requestUserInput";
const COMMAND: &str = "item/commandExecution/requestApproval";
const FILE: &str = "item/fileChange/requestApproval";

#[derive(Default)]
pub(super) struct Requests {
    pending: Option<Pending>,
    seen: HashSet<String>,
    previews: HashMap<String, Value>,
}

struct Pending {
    id: Value,
    item: String,
    reply: Reply,
}

enum Reply {
    Approval {
        action: Value,
        decision: BoxFuture<'static, Result<bool>>,
    },
    Question(BoxFuture<'static, Result<Value>>),
}

impl Pending {
    async fn answer(&mut self, cwd: &Path) -> Result<Value> {
        match &mut self.reply {
            Reply::Approval {
                action,
                decision: choice,
            } => {
                let allow = choice.await? && valid_paths(cwd, action);
                Ok(decision(&self.id, allow))
            }
            Reply::Question(reply) => Ok(json!({"id":self.id,"result":reply.await?})),
        }
    }
}

impl Requests {
    // A provider withdrawal wins a race with an answer. Keep each future
    // pinned across notifications until it resolves or is withdrawn.
    pub(super) async fn while_pending(
        &mut self,
        io: &mut Peer,
        cwd: &Path,
    ) -> Result<Option<Value>> {
        let Some(prompt) = &mut self.pending else {
            return Ok(None);
        };
        tokio::select! {
            biased;
            incoming = io.recv() => incoming.map(Some),
            answer = prompt.answer(cwd) => {
                io.send(answer?).await?;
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
        Some(match stale.reply {
            Reply::Approval { .. } => decision(&stale.id, false),
            Reply::Question(_) => json!({"id":stale.id,"result":{"answers":{}}}),
        })
    }

    pub(super) fn resolved(&mut self, request: &Value) {
        if self.pending.as_ref().is_some_and(|p| p.id == *request) {
            self.pending = None;
        }
    }

    pub(super) fn remember(&mut self, item: &Value) -> Result<()> {
        if matches!(
            item["type"].as_str(),
            Some("fileChange" | "commandExecution")
        ) {
            ensure!(
                self.previews.len() < 16 && item.to_string().len() <= MAX_PENDING,
                "Codex preview backlog exceeded"
            );
            self.previews
                .insert(id(&item["id"])?.to_owned(), item.clone());
        }
        Ok(())
    }

    /// Observe every update, including unknown methods, before dispatching a
    /// callback. Return true for a request, false for a notification.
    pub(super) async fn handle(
        &mut self,
        io: &mut Peer,
        task: &Task,
        frame: &Value,
        method: &str,
        current: bool,
    ) -> Result<bool> {
        let params = &frame["params"];
        let preview = if current && let Some(item) = item_id(method, params)? {
            if let Some(decline) = self.invalidate(item)
                && method != "item/completed"
            {
                io.send(decline).await?;
            }
            self.previews.remove(item)
        } else {
            None
        };
        let Some(request) = frame.get("id") else {
            return Ok(false);
        };
        ensure!(
            id(request).is_ok() || request.is_i64() || request.is_u64(),
            "Invalid Codex request ID"
        );
        ensure!(
            self.seen.len() < 2048 && self.seen.insert(request.to_string()),
            "Duplicate or excessive Codex requests"
        );

        if self.pending.is_none()
            && current
            && method == QUESTION
            && let Some(prompt) = question(io, request, params)
        {
            self.pending = Some(prompt);
        } else if self.pending.is_none()
            && task.edit
            && let Some(item) = preview
            && let Some(action) = action(method, params, &task.cwd, &item)
        {
            self.pending = Some(Pending {
                id: request.clone(),
                item: id(&params["itemId"])?.to_owned(),
                reply: Reply::Approval {
                    decision: Box::pin(io.approve(action.clone())),
                    action,
                },
            });
        } else {
            io.send(refuse(frame)).await?;
        }
        Ok(true)
    }
}

fn decision(id: &Value, accept: bool) -> Value {
    json!({"id":id,"result":{"decision":if accept {"accept"} else {"decline"}}})
}

pub(super) fn refuse(frame: &Value) -> Value {
    let id = &frame["id"];
    let result = match frame["method"].as_str() {
        Some(COMMAND | FILE) => return decision(id, false),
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

// A malformed replacement must not leave the previous preview usable.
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
