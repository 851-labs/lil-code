//! Translate live ACP updates into visible text, plan steps and tool activity.
use anyhow::{Context, Result, bail};
use miso_protocol::{PlanStatus, PlanStep, ToolCall, ToolState};
use serde_json::Value;

use crate::tools::Tools;
use crate::{Event, Peer};

pub(super) async fn apply(io: &mut Peer, tools: &mut Tools, update: &Value) -> Result<()> {
    match update["sessionUpdate"].as_str() {
        Some("plan") => io.plan(None, plan(update)?)?,
        Some("tool_call" | "tool_call_update") => tool_activity(io, tools, update)?,
        _ => {}
    }
    if let Some(event) = event(update)? {
        io.event(event).await?;
    }
    Ok(())
}

pub(super) fn event(update: &Value) -> Result<Option<Event>> {
    let content = &update["content"];
    match update["sessionUpdate"].as_str() {
        Some("agent_message_chunk") if content["type"] == "text" => Ok(Some(Event::Text(
            content["text"]
                .as_str()
                .context("invalid_agent_text")?
                .to_owned(),
        ))),
        // Thoughts, replay metadata and unadvertised content never become agent text.
        _ => Ok(None),
    }
}

fn plan(update: &Value) -> Result<Vec<PlanStep>> {
    let mut steps = Vec::new();
    for entry in update["entries"].as_array().context("invalid_plan")? {
        let status = match entry["status"].as_str() {
            Some("pending") => PlanStatus::Pending,
            Some("in_progress") => PlanStatus::InProgress,
            Some("completed") => PlanStatus::Completed,
            _ => bail!("invalid_plan_step"),
        };
        steps.push(PlanStep {
            step: entry["content"]
                .as_str()
                .context("invalid_plan_step")?
                .to_owned(),
            status,
        });
    }
    Ok(steps)
}

fn tool_activity(io: &mut Peer, tools: &mut Tools, update: &Value) -> Result<()> {
    let id = update["toolCallId"].as_str().context("invalid_tool_call")?;
    if update["sessionUpdate"] == "tool_call" {
        let tool = match update["kind"].as_str() {
            Some("execute") => ToolCall::Command {
                command: None,
                exit_code: None,
            },
            Some("read") => ToolCall::Read { path: None },
            Some("edit" | "delete" | "move") => ToolCall::Edit {
                path: None,
                created: None,
                added: None,
                removed: None,
            },
            Some("search" | "fetch") => ToolCall::Search {
                query: None,
                scope: None,
            },
            _ => ToolCall::Other,
        };
        tools.start(io.output.as_mut(), id, tool)?;
    }
    if let Some(parts) = update["content"].as_array() {
        // Diffs and terminals carry paths and native IDs. Keep only text.
        let text = parts
            .iter()
            .filter(|p| p["type"] == "content" && p["content"]["type"] == "text")
            .filter_map(|p| p["content"]["text"].as_str())
            .collect::<String>();
        // Check every update, since the next one replaces it. Otherwise the
        // rest of a split credential would look harmless on its own.
        let text = io.clean(text).unwrap_or_else(|| "[redacted]".into());
        tools.receive(id, text);
    }
    let state = match update["status"].as_str() {
        Some("completed") => ToolState::Completed,
        Some("failed") => ToolState::Failed,
        _ => return Ok(()),
    };
    // Other visible text can arrive between an update and the result.
    let output = tools.output(id).and_then(|text| io.clean(text));
    tools.end(io.output.as_mut(), id, state, output)
}
