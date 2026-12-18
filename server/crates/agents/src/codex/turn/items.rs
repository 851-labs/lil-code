//! Normalize activity and emit each text byte once. A completed item may
//! contain the entire message, including all previously streamed deltas.
use super::super::{MAX_PENDING, id};
use crate::{Event, Peer, tools::Tools};
use anyhow::{Context, Result, ensure};
use lil_code_protocol::{ToolKind, ToolOutcome, ToolProgress};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Items {
    tools: Tools,
    text: HashMap<String, String>,
    buffered: usize,
}

impl Items {
    pub(super) fn start(&mut self, io: &mut Peer, item: &Value) -> Result<()> {
        let native = id(&item["id"])?;
        if let Some(kind) = tool_kind(item) {
            self.tools.start(io.output.as_mut(), native, kind)?;
        }

        Ok(())
    }

    pub(super) async fn update(&mut self, io: &mut Peer, method: &str, p: &Value) -> Result<()> {
        match method {
            "turn/plan/updated" => {
                io.plan(
                    serde_json::from_value(p["explanation"].clone())?,
                    serde_json::from_value(p["plan"].clone())?,
                )?;
            }
            "item/commandExecution/outputDelta" | "item/fileChange/outputDelta" => {
                self.tools
                    .update(io.output.as_mut(), id(&p["itemId"])?, ToolProgress::Output)?;
            }
            "item/mcpToolCall/progress" => {
                self.tools
                    .update(io.output.as_mut(), id(&p["itemId"])?, ToolProgress::Working)?;
            }
            "item/fileChange/patchUpdated" => {
                self.tools
                    .update(io.output.as_mut(), id(&p["itemId"])?, ToolProgress::Changed)?;
            }

            "item/agentMessage/delta" => self.delta(io, p).await?,
            "item/completed" => self.complete(io, &p["item"]).await?,
            _ => {}
        }
        Ok(())
    }

    async fn delta(&mut self, io: &mut Peer, p: &Value) -> Result<()> {
        let delta = p["delta"].as_str().context("Invalid text delta")?;
        if !delta.is_empty() {
            ensure!(self.text.len() < 512, "Too many active Codex messages");
            self.buffered += delta.len();
            ensure!(self.buffered <= MAX_PENDING, "Codex item backlog exceeded");
            self.text
                .entry(id(&p["itemId"])?.to_owned())
                .or_default()
                .push_str(delta);
            io.event(Event::Text(delta.to_owned())).await?;
        }

        Ok(())
    }

    async fn complete(&mut self, io: &mut Peer, item: &Value) -> Result<()> {
        if tool_kind(item).is_some() {
            let outcome = match item["status"].as_str() {
                Some("completed") => ToolOutcome::Completed,
                Some("declined") => ToolOutcome::Declined,
                Some("failed") => ToolOutcome::Failed,
                _ => ToolOutcome::Interrupted,
            };
            self.tools
                .end(io.output.as_mut(), id(&item["id"])?, outcome)?;
        }
        match item["type"].as_str() {
            Some("agentMessage") => {
                let seen = self.text.remove(id(&item["id"])?).unwrap_or_default();
                self.buffered -= seen.len();
                let final_text = item["text"].as_str().context("Invalid agent message")?;
                let tail = final_text
                    .strip_prefix(&seen)
                    .context("Codex revised emitted text")?;
                if !tail.is_empty() {
                    io.event(Event::Text(tail.to_owned())).await?;
                }
            }
            Some("commandExecution" | "mcpToolCall" | "dynamicToolCall" | "fileChange") => {
                let text = tool_text(item);
                if !text.is_empty() {
                    io.event(Event::Tool(text)).await?;
                }
            }
            _ => {}
        }

        Ok(())
    }
}

fn tool_kind(item: &Value) -> Option<ToolKind> {
    Some(match item["type"].as_str()? {
        "commandExecution" => ToolKind::Command,
        "fileChange" => ToolKind::FileChange,
        "mcpToolCall" => ToolKind::Mcp,
        "dynamicToolCall" => ToolKind::Dynamic,
        "webSearch" => ToolKind::Search,
        _ => return None,
    })
}

// Provider payloads include raw arguments, paths, arbitrary nested metadata
// and sometimes an entire error object. Keep only explicit text output.
fn tool_text(item: &Value) -> String {
    let mut text = item["aggregatedOutput"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    for parts in [&item["result"]["content"], &item["contentItems"]] {
        for part in parts.as_array().into_iter().flatten() {
            if matches!(part["type"].as_str(), Some("text" | "inputText"))
                && let Some(body) = part["text"].as_str()
            {
                text.push_str(body);
            }
        }
    }
    if text.len() > 64 * 1024 {
        text.truncate(text.floor_char_boundary(64 * 1024));
        text.push_str("\n[truncated]");
    }
    text
}
