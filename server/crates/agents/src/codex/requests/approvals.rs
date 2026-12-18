//! Accept a single concrete action only when the preview, callback and
//! checkout all agree. Validate paths again when sending a human decision.
use super::{COMMAND, FILE, id};
use serde_json::{Value, json};
use std::path::{Component, Path};

// Reject changes outside the checkout, including a move destination or an
// existing symlink. The OS sandbox remains the enforcement boundary.
fn in_checkout(cwd: &Path, raw: &Value) -> bool {
    let Some(path) = raw.as_str().filter(|s| !s.is_empty()) else {
        return false;
    };
    let absolute = cwd.join(path);
    let Ok(relative) = absolute.strip_prefix(cwd) else {
        return false;
    };
    let mut prefix = cwd.to_owned();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return false;
        };
        prefix.push(part);
        match prefix.symlink_metadata() {
            Ok(meta) if meta.is_symlink() => return false,
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    prefix != cwd
}

// Network prompts can authorize other queued requests and a grantRoot
// can persist for the entire session. Reject any unrecognized non-null field.
fn supported_parameter(method: &str, name: &str) -> bool {
    match name {
        "threadId" | "turnId" | "itemId" | "startedAtMs" | "reason" | "availableDecisions" => true,
        "command"
        | "cwd"
        | "kind"
        | "approvalId"
        | "commandActions"
        | "proposedExecpolicyAmendment"
        | "proposedNetworkPolicyAmendments" => method == COMMAND,
        _ => false,
    }
}

fn supports_once(method: &str, params: &Value) -> bool {
    let Some(fields) = params.as_object() else {
        return false;
    };
    let choices = &params["availableDecisions"];
    fields
        .iter()
        .all(|(name, value)| value.is_null() || supported_parameter(method, name))
        && (params["reason"].is_null() || params["reason"].is_string())
        && (choices.is_null()
            || choices
                .as_array()
                .is_some_and(|list| list.iter().any(|v| v == "accept")))
}

pub(super) fn action(method: &str, p: &Value, cwd: &Path, item: &Value) -> Option<Value> {
    if id(&p["itemId"]).ok()? != id(&item["id"]).ok()?
        || item["status"] != "inProgress"
        || !supports_once(method, p)
    {
        return None;
    }
    let mut action = match method {
        COMMAND
            if item["type"] == "commandExecution"
                && (p["kind"].is_null() || p["kind"] == "command")
                && p["command"] == item["command"]
                && p["cwd"] == item["cwd"] =>
        {
            let command = p["command"].as_str().filter(|c| !c.trim().is_empty())?;
            json!({"kind":"command","command":command,"cwd":p["cwd"]})
        }
        FILE if item["type"] == "fileChange" => {
            json!({"kind":"fileChange","changes":item["changes"],"cwd":cwd})
        }
        _ => return None,
    };
    action["scope"] = json!("once");
    action["reason"] = p["reason"].clone();
    (action.to_string().len() <= 64 * 1024 && valid_paths(cwd, &action)).then_some(action)
}

// Recheck after the human decision in case a path became a symlink meanwhile.
pub(super) fn valid_paths(cwd: &Path, action: &Value) -> bool {
    if !cwd.is_dir() || cwd.canonicalize().ok().as_deref() != Some(cwd) {
        return false;
    }
    match action["kind"].as_str() {
        Some("command") => action["cwd"].as_str().is_some_and(|dir| {
            let path = Path::new(dir);
            path.is_absolute() && (path == cwd || in_checkout(cwd, &action["cwd"])) && path.is_dir()
        }),
        Some("fileChange") => action["changes"].as_array().is_some_and(|changes| {
            !changes.is_empty()
                && changes.iter().all(|change| {
                    in_checkout(cwd, &change["path"])
                        && ["move_path", "movePath"].iter().all(|name| {
                            let target = &change["kind"][*name];
                            target.is_null() || in_checkout(cwd, target)
                        })
                        && change["diff"].is_string()
                        && matches!(
                            change["kind"]["type"].as_str(),
                            Some("add" | "update" | "delete")
                        )
                })
        }),
        _ => false,
    }
}
