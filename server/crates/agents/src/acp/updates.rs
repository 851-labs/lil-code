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
    let sink = io.output.as_mut();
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
        tools.start(sink, id, tool)?;
    }
    match update["status"].as_str() {
        Some("completed") => tools.end(sink, id, ToolState::Completed),
        Some("failed") => tools.end(sink, id, ToolState::Failed),
        _ => Ok(()),
    }
}
