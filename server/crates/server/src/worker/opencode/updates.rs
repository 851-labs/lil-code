//! Translate live ACP updates into visible text, plan steps and tool activity.
use anyhow::{Context, Result, bail};
use lil_code_protocol::{PlanStatus, PlanStep, ToolKind, ToolOutcome, ToolProgress};
use serde_json::Value;

use crate::threads::interaction::Tools;
use crate::worker::{Event, Peer};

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
        Some("tool_call" | "tool_call_update") => {
            // Never interleave raw titles or IDs between text fragments.
            // The credential filter must see uninterrupted output.
            let mut text = String::new();
            for part in content.as_array().into_iter().flatten() {
                if part["type"] == "content"
                    && part["content"]["type"] == "text"
                    && let Some(body) = part["content"]["text"].as_str()
                {
                    text.push_str(body);
                }
            }
            Ok((!text.is_empty()).then_some(Event::Tool(text)))
        }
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
    let sink = &io.output.sink;
    if update["sessionUpdate"] == "tool_call" {
        let tool = match update["kind"].as_str() {
            Some("execute") => ToolKind::Command,
            Some("read") => ToolKind::Read,
            Some("edit" | "delete" | "move") => ToolKind::FileChange,
            Some("search" | "fetch") => ToolKind::Search,
            _ => ToolKind::Other,
        };
        tools.start(sink, id, tool)?;
    }
    if update["content"].is_array() {
        tools.update(sink, id, ToolProgress::Output)?;
    } else if update["status"] == "in_progress" {
        tools.update(sink, id, ToolProgress::Working)?;
    }
    match update["status"].as_str() {
        Some("completed") => tools.end(sink, id, ToolOutcome::Completed),
        Some("failed") => tools.end(sink, id, ToolOutcome::Failed),
        _ => Ok(()),
    }
}
