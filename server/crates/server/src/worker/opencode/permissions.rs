//! Accept only one fully specified action. Every approved command or file
//! change must match its advertised location and preview exactly.
use std::path::{Component, Path};

use anyhow::Result;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

const MAX_ACTION: usize = 64 * 1024;

pub(super) fn action(request: &Value, cwd: &Path) -> Option<Value> {
    if request.to_string().len() > MAX_ACTION || !valid_choices(request["options"].as_array()?) {
        return None;
    }
    let tool = &request["toolCall"];
    let input = &tool["rawInput"];
    if tool["status"] != "pending" || !tool["_meta"]["opencode/child-session"].is_null() {
        return None;
    }
    if tool["toolCallId"].as_str()?.trim().is_empty()
        || tool["title"].as_str()?.trim().is_empty()
        || input.as_object()?.is_empty()
    {
        return None;
    }
    let locations = tool["locations"].as_array()?;
    let [location] = locations.as_slice() else {
        return None;
    };
    let target = location["path"].as_str()?;
    if !within_project(Path::new(target), cwd) {
        return None;
    }
    let name = tool["name"].as_str()?;
    let mut action = match (tool["kind"].as_str()?, name) {
        ("execute", "shell" | "bash") => command(input, cwd, Path::new(target))?,
        // Fuzzy patch application cannot be matched to the preview.
        ("edit", "edit" | "write") => file_change(name, tool, cwd, target)?,
        _ => return None,
    };
    action["scope"] = json!("once");
    action["toolCallId"] = tool["toolCallId"].clone();
    action["title"] = tool["title"].clone();
    action["rawInput"] = input.clone();
    (action.to_string().len() <= MAX_ACTION).then_some(action)
}

// OpenCode translates option IDs directly to its own decisions. Check both
// the advertised kind and its ID. Never infer authority from a display name.
fn valid_choices(options: &[Value]) -> bool {
    let mut allow = false;
    let mut reject = false;
    let mut always = false;
    for option in options {
        match (option["kind"].as_str(), option["optionId"].as_str()) {
            (Some("allow_once"), Some("once")) if !allow => allow = true,
            (Some("reject_once"), Some("reject")) if !reject => reject = true,
            (Some("allow_always"), Some("always")) if !always => always = true,
            _ => return false,
        }
    }
    allow && reject
}

// A second spelling can hide a conflicting target. Require exactly one.
fn single_path<'a>(input: &'a Value, first: &str, second: &str) -> Option<&'a str> {
    match (input.get(first), input.get(second)) {
        (Some(value), None) | (None, Some(value)) => value.as_str(),
        _ => None,
    }
}

fn command(input: &Value, cwd: &Path, target: &Path) -> Option<Value> {
    let command = input["command"].as_str().filter(|s| !s.trim().is_empty())?;
    let path = cwd.join(single_path(input, "workdir", "cwd")?);
    if path.as_os_str() != target.as_os_str() || !path.is_dir() || input.get("cmd").is_some() {
        return None;
    }
    Some(json!({"kind":"command","command":command,"cwd":path}))
}

fn file_change(name: &str, tool: &Value, cwd: &Path, target: &str) -> Option<Value> {
    let input = &tool["rawInput"];
    let changes = tool["content"].as_array()?;
    let [diff] = changes.as_slice() else {
        return None;
    };
    let file = single_path(input, "path", "filePath")?;
    let path = Path::new(target);
    if cwd.join(file).as_os_str() != path.as_os_str()
        || path.is_dir()
        || diff["type"] != "diff"
        || diff["path"] != target
        || !matches!(diff.get("oldText"), Some(Value::Null | Value::String(_)))
        || !matches_preview(name, input, diff)
    {
        return None;
    }
    Some(json!({"kind":"fileChange","changes":changes,"cwd":cwd}))
}

// Only authorize a write or one exact, unambiguous literal replacement. Do
// not accept hidden alternate targets, extra edits, or fuzzy matching.
fn matches_preview(name: &str, input: &Value, diff: &Value) -> bool {
    let (Some(fields), Some(after)) = (input.as_object(), diff["newText"].as_str()) else {
        return false;
    };
    // The caller has already validated exactly one path field.
    if name == "write" {
        return fields.len() == 2 && input["content"] == after;
    }
    let (Some(before), Some(old), Some(new)) = (
        diff["oldText"].as_str(),
        input["oldString"].as_str(),
        input["newString"].as_str(),
    ) else {
        return false;
    };
    let expected_fields = match input.get("replaceAll") {
        None => 3,
        Some(Value::Bool(false)) => 4,
        _ => return false,
    };
    fields.len() == expected_fields
        && !old.is_empty()
        && old != new
        && before.contains(old)
        && before.find(old) == before.rfind(old)
        && before.replacen(old, new, 1) == after
}

// Refuse ambiguous targets and symlinks. This filters misleading prompts.
// The worker's OS sandbox must independently constrain actual file access.
fn within_project(path: &Path, cwd: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(cwd) else {
        return false;
    };
    let mut check = cwd.to_owned();
    for part in relative.components() {
        let Component::Normal(name) = part else {
            return false;
        };
        check.push(name);
        match check.symlink_metadata() {
            Ok(m) if !m.is_file() && !m.is_dir() => return false,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    true
}

pub(super) fn decision(id: &Value, answer: Option<bool>) -> Value {
    let outcome = match answer {
        Some(allow) => json!({"outcome":"selected","optionId":if allow {"once"} else {"reject"}}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
}

pub(super) struct Pending {
    pub(super) id: Value,
    pub(super) tool_id: String,
    pub(super) answer: BoxFuture<'static, Result<bool>>,
}

// ACP tool updates are partial. Any update to this call can supersede the
// reviewed action. Drop the approval future before replying to the peer.
pub(super) fn invalidate_tool(pending: &mut Option<Pending>, update: &Value) -> Option<Value> {
    if update["toolCallId"] == pending.as_ref()?.tool_id {
        let id = pending.take()?.id;
        return Some(decision(&id, None));
    }
    None
}
