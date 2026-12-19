//! Match an App Server dynamic function call to its item, thread and turn.
//! Keep reading while a human decides. An unsolicited completion or a
//! disconnected provider withdraws the request and its pending approval.
use super::{Peer, id, native_codex};
use crate::{Interrupted, project::Calls};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::ToolOutcome;
use serde_json::{Value, json};
use std::collections::{HashSet, VecDeque};

#[derive(Default)]
pub(super) struct Project {
    calls: Calls,
    requests: HashSet<Value>,
    running: HashSet<String>,
}

impl Project {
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
                    current
                        && self.requests.insert(frame["id"].clone())
                        && self.running.insert(call.into()),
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
            match message["method"].as_str() {
                Some("serverRequest/resolved") => params["requestId"] == *request,
                Some("item/completed") => params["item"]["id"] == call,
                Some("thread/closed" | "turn/completed" | "error") => true,
                _ => false,
            }
        };
        ensure!(!queue.iter().any(withdrawn), Interrupted);
        let mut active =
            self.calls
                .start(io.output.as_mut(), call, id(&p["tool"])?, &p["arguments"])?;
        let mut budget = super::super::MAX_PENDING
            .checked_sub(serde_json::to_vec(queue)?.len())
            .context("Tool backlog")?;
        let reply = loop {
            tokio::select! {
                biased;
                incoming = io.recv() => {
                    let incoming = incoming?;
                    native_codex::validate_frame(&incoming, true, true)?;
                    ensure!(!withdrawn(&incoming), Interrupted);
                    budget = budget.checked_sub(serde_json::to_vec(&incoming)?.len()).context("Tool backlog")?;
                    ensure!(queue.len() < 512, "Tool backlog");
                    queue.push_back(incoming);
                }
                reply = &mut active.work => break reply?,
            }
        };
        active.finish(io.output.as_mut(), &reply)?;
        io.send(json!({
            "id":request,
            "result":{"success":reply.outcome == ToolOutcome::Completed,
                "contentItems":[{"type":"inputText","text":reply.text}]}
        }))
        .await
    }
}
