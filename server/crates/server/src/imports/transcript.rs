//! Decode one complete, self-contained transcript. Providers use different
//! history rules, so select the visible branch before enforcing preview limits.

use super::{format_error, project_error};
use crate::{Error, Result};
use lil_code_protocol::{SessionMessage, SessionSource};
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

const MAX_ROW: usize = 2 * 1024 * 1024;
const MAX_LINES: usize = 32_768;
const NON_TEXT_INPUT: &str = "[Non-text input omitted]";

pub(super) fn parse(
    body: &str,
    source: SessionSource,
    directory: &str,
) -> Result<(String, Vec<SessionMessage>)> {
    let rows = body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(i, line)| {
            if i >= MAX_LINES || line.len() > MAX_ROW {
                return Err(Error::invalid(
                    "Session exceeds the line count or size limit",
                ));
            }
            serde_json::from_str::<Value>(line).map_err(|_| format_error())
        });
    match source {
        SessionSource::Codex => codex(rows, directory),
        SessionSource::Claude => claude(rows, directory),
    }
}

fn string<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(format_error)
}

fn uuid(row: &Value, key: &str) -> Result<Uuid> {
    Uuid::parse_str(string(row, key)?).map_err(|_| format_error())
}

fn plain(blocks: &Value, kind: &str) -> Result<String> {
    let mut text = String::new();
    for block in blocks.as_array().ok_or_else(format_error)? {
        if string(block, "type")? == kind {
            text.push_str(block["text"].as_str().ok_or_else(format_error)?);
        }
    }
    Ok(text)
}

// Legacy and paginated rollouts choose different persisted event types.
// Never fall back to raw response_item data (it includes model-only context).
// https://github.com/openai/codex/blob/3acc7769ec599234d775046da8b7b8ff9bd12bd0/codex-rs/rollout/src/policy.rs#L141-L184
// https://github.com/openai/codex/blob/3acc7769ec599234d775046da8b7b8ff9bd12bd0/codex-rs/protocol/src/items.rs#L60-L103
fn codex(
    mut rows: impl Iterator<Item = Result<Value>>,
    cwd: &str,
) -> Result<(String, Vec<SessionMessage>)> {
    let first = rows.next().ok_or_else(format_error)??;
    let meta = &first["payload"];
    if first["type"] != "session_meta"
        || !meta["history_base"].is_null()
        || !meta["subagent_history_start_ordinal"].is_null()
    {
        return Err(format_error());
    }
    let id = uuid(meta, "id")?.to_string();
    if string(meta, "cwd")? != cwd {
        return Err(project_error());
    }
    let paginated = match meta.get("history_mode") {
        None => false,
        Some(mode) if mode == "legacy" => false,
        Some(mode) if mode == "paginated" => true,
        _ => return Err(format_error()),
    };
    let mut messages = Vec::new();
    let mut turn_starts = Vec::new();
    for row in rows {
        let row = row?;
        let event = &row["payload"];
        match string(&row, "type")? {
            "session_meta" => return Err(format_error()),
            "turn_context" if !event["cwd"].is_null() && event["cwd"] != cwd => {
                return Err(project_error());
            }
            "event_msg" => {}
            _ => continue,
        }
        let kind = string(event, "type")?;
        if kind == "thread_rolled_back" {
            let count = event["num_turns"].as_u64().ok_or_else(format_error)?;
            let count = usize::try_from(count).map_err(|_| format_error())?;
            let keep = turn_starts
                .len()
                .checked_sub(count)
                .ok_or_else(format_error)?;
            if let Some(&end) = turn_starts.get(keep) {
                messages.truncate(end);
                turn_starts.truncate(keep);
            }
            continue;
        }
        let Some(mut message) = codex_message(kind, event, &id, paginated)? else {
            continue;
        };
        if message.role == "user" {
            turn_starts.push(messages.len());
            // Keep a turn boundary for image-only prompts.
            if message.text.trim().is_empty() {
                message.text = NON_TEXT_INPUT.into();
            }
        }
        if !message.text.trim().is_empty() {
            messages.push(message);
        }
    }
    Ok((id, messages))
}

fn codex_message(
    kind: &str,
    event: &Value,
    session_id: &str,
    paginated: bool,
) -> Result<Option<SessionMessage>> {
    let legacy_text = || {
        event["message"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(format_error)
    };
    let (role, text) = match (paginated, kind) {
        (false, "user_message") => ("user", legacy_text()?),
        (false, "agent_message") if event["moderation"].is_null() => ("assistant", legacy_text()?),
        (true, "item_completed") => {
            if event["thread_id"] != session_id {
                return Err(format_error());
            }
            let item = &event["item"];
            match string(item, "type")? {
                "UserMessage" => ("user", plain(&item["content"], "text")?),
                "AgentMessage" if item["moderation"].is_null() => {
                    ("assistant", plain(&item["content"], "Text")?)
                }
                _ => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(SessionMessage {
        role: role.into(),
        text,
    }))
}

// Follow the newest main branch through parentUuid, never logicalParentUuid
// or every line in file order. Only text blocks are retained. No tool results,
// sidechain/team sessions, synthetic prompts or compaction summaries.
// https://github.com/anthropics/claude-agent-sdk-python/blob/1988d83c66b805b6cb46e9745731fe487549d2a5/src/claude_agent_sdk/_internal/sessions.py#L928-L1053
fn claude(
    rows: impl Iterator<Item = Result<Value>>,
    cwd: &str,
) -> Result<(String, Vec<SessionMessage>)> {
    let mut entries = HashMap::new();
    let mut leaf = None;
    let mut session = None;
    for row in rows {
        let row = row?;
        let role = string(&row, "type")?;
        if !matches!(
            role,
            "user" | "assistant" | "system" | "progress" | "attachment"
        ) {
            continue;
        }
        let key = uuid(&row, "uuid")?;
        let parent = if row["parentUuid"].is_null() {
            None
        } else {
            Some(uuid(&row, "parentUuid")?)
        };
        let message = if is_main_message(&row, role) {
            let sid = uuid(&row, "sessionId")?;
            if session.is_some_and(|existing| existing != sid) {
                return Err(format_error());
            }
            session = Some(sid);
            if string(&row, "cwd")? != cwd {
                return Err(project_error());
            }
            // A tool-only leaf can still identify the newest branch.
            leaf = Some(key);
            claude_message(&row["message"], role)?
        } else {
            None
        };
        if entries.insert(key, (parent, message)).is_some() {
            return Err(format_error());
        }
    }
    let mut messages = Vec::new();
    while let Some(id) = leaf {
        // Removing consumed links rejects cycles and truncated chains.
        let (parent, message) = entries.remove(&id).ok_or_else(format_error)?;
        if let Some(m) = message {
            messages.push(m);
        }
        leaf = parent;
    }
    messages.reverse();
    Ok((session.ok_or_else(format_error)?.to_string(), messages))
}

fn is_main_message(row: &Value, role: &str) -> bool {
    matches!(role, "user" | "assistant")
        && row["teamName"].is_null()
        && [
            "isSidechain",
            "isMeta",
            "isCompactSummary",
            "isApiErrorMessage",
            "isSynthetic",
        ]
        .iter()
        .all(|k| row[*k].is_null() || row[*k] == false)
}

fn claude_message(message: &Value, role: &str) -> Result<Option<SessionMessage>> {
    if message["role"] != role {
        return Err(format_error());
    }
    let content = &message["content"];
    let mut text = match content.as_str() {
        Some(text) => text.to_owned(),
        None => plain(content, "text")?,
    };
    if text.trim().is_empty() {
        let has_attachment = content.as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b["type"] == "image" || b["type"] == "document")
        });
        if role != "user" || !has_attachment {
            return Ok(None);
        }
        text = NON_TEXT_INPUT.into();
    }
    Ok(Some(SessionMessage {
        role: role.into(),
        text,
    }))
}
