//! Match an App Server dynamic function call to its item, thread and turn.
//! Keep reading while a human decides. An unsolicited completion or a
//! disconnected provider withdraws the request and its pending approval.
use super::{Peer, id, native_codex};
use crate::{Interrupted, project::Calls};
use anyhow::{Context, Result, ensure};
use miso_protocol::{Access, ToolState};
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

pub(super) struct Project {
    calls: Calls,
    running: HashSet<String>,
}

impl Project {
    pub(super) fn new(access: Access) -> Self {
        Self {
            calls: Calls::new(access),
            running: HashSet::new(),
        }
    }

    pub(super) async fn handle(
        &mut self,
        io: &mut Peer,
        frame: &Value,
        current: bool,
        early: &mut VecDeque<Value>,
    ) -> Result<bool> {
        let p = &frame["params"];
        let item = &p["item"];
        match frame["method"].as_str() {
            Some("item/started") if item["type"] == "dynamicToolCall" => {
                ensure!(
                    current && item["status"] == "inProgress",
                    "Unexpected project tool"
                );
                self.calls
                    .announce(id(&item["id"])?, id(&item["tool"])?, &item["arguments"])?;
            }
            Some("item/tool/call") => {
                let call = id(&p["callId"])?;
                ensure!(
                    current && self.running.insert(call.into()),
                    "Unexpected project callback"
                );
                self.dispatch(io, frame, early).await?;
            }
            Some("item/completed") if item["type"] == "dynamicToolCall" => {
                ensure!(
                    current && self.running.remove(id(&item["id"])?),
                    "Unexpected project completion"
                );
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn finish(&self) -> Result<()> {
        ensure!(self.running.is_empty(), "Incomplete project call");
        self.calls.finish()
    }

    async fn dispatch(
        &mut self,
        io: &mut Peer,
        frame: &Value,
        queue: &mut VecDeque<Value>,
    ) -> Result<()> {
        let p = &frame["params"];
        let request = &frame["id"];
        let call = id(&p["callId"])?;
        let withdrawn = |message: &Value| {
            let params = &message["params"];
            if message.get("method").is_some() && message["id"] == *request {
                return true;
            }
            match message["method"].as_str() {
                Some("serverRequest/resolved") => params["requestId"] == *request,
                Some("item/started" | "item/completed") => params["item"]["id"] == call,
                Some("item/tool/call") => params["callId"] == call,
                // A final notification from a retired ephemeral thread
                // cannot withdraw the live tool. Ambiguous IDs still can.
                Some("thread/closed" | "turn/completed") => {
                    id(&params["threadId"]).is_err() || params["threadId"] == p["threadId"]
                }
                Some("error") => true,
                _ => false,
            }
        };
        ensure!(!queue.iter().any(withdrawn), Interrupted);
        let mut active = self.calls.start(
            io.output.as_mut(),
            &io.provider,
            &mut io.metadata,
            call,
            id(&p["tool"])?,
            &p["arguments"],
        )?;
        io.visible = true;
        let mut budget = super::super::MAX_PENDING
            .checked_sub(serde_json::to_vec(queue)?.len())
            .context("Tool backlog")?;
        let mut reply = loop {
            tokio::select! {
                biased;
                incoming = io.recv() => {
                    let incoming = incoming?;
                    native_codex::validate_frame(&incoming, &io.provider, Some(io.access))?;
                    super::check_account(&incoming, true)?;
                    ensure!(!withdrawn(&incoming), Interrupted);
                    budget = budget.checked_sub(serde_json::to_vec(&incoming)?.len()).context("Tool backlog")?;
                    ensure!(queue.len() < 512, "Tool backlog");
                    queue.push_back(incoming);
                }
                reply = &mut active.work => break reply?,
            }
        };
        if io.provider.contains_credential(&reply.text)
            || io.provider.contains_credential(&reply.summary)
            || (!io.provider.native()
                && serde_json::from_str::<Value>(&reply.text)
                    .is_ok_and(|value| io.provider.contains_credential_in(&value)))
        {
            reply.text = "[redacted]".into();
            reply.summary = "[redacted]".into();
        }
        active.finish(io, &reply)?;
        io.send(json!({
            "id":request,
            "result":{"success":reply.outcome == ToolState::Completed,
                "contentItems":[{"type":"inputText","text":reply.text}]}
        }))
        .await
    }
}
