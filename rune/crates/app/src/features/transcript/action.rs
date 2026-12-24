//! What an agent asks permission to do. Only an exact, familiar shape can be
//! allowed. Anything extra or missing makes the whole action unfamiliar.

use super::chat::Chat;
use lil_rune_core::model::Approval;
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The built-in test agent's harmless action.
    Demo(String),
    Command {
        command: String,
        /// Runs offline in a temporary copy, so files here don't change.
        isolated: bool,
    },
    Files(Vec<Change>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// `None` for a new file.
    pub old: Option<String>,
    pub new: String,
}

/// Fields an agent may add to describe its own call.
const DETAILS: [&str; 4] = ["scope", "toolCallId", "title", "rawInput"];

/// Read an action, or `None` if any part of it is unfamiliar.
pub fn read(approval: &Approval) -> Option<Action> {
    let action = approval.action.as_object()?;
    let folder = || filled(action, "cwd").filter(|cwd| *cwd == approval.cwd);
    match action.get("kind")?.as_str()? {
        "demo" => {
            only(action, &["kind", "description"])?;
            Some(Action::Demo(filled(action, "description")?.into()))
        }
        "command" => {
            folder()?;
            let command = filled(action, "command")?.to_owned();
            let isolated = match (action.get("isolatedCopy"), action.get("network")) {
                (None, None) => false,
                (Some(Value::Bool(true)), Some(Value::Bool(false))) => true,
                _ => return None,
            };
            if isolated {
                only(
                    action,
                    &["kind", "cwd", "command", "isolatedCopy", "network"],
                )?;
            } else {
                described(action, &["kind", "cwd", "command"])?;
            }
            Some(Action::Command { command, isolated })
        }
        "fileChange" => {
            folder()?;
            described(action, &["kind", "cwd", "changes"])?;
            let changes = action.get("changes")?.as_array()?;
            let changes: Option<Vec<_>> = changes.iter().map(change).collect();
            changes
                .filter(|changes| !changes.is_empty())
                .map(Action::Files)
        }
        _ => None,
    }
}

fn change(value: &Value) -> Option<Change> {
    let change = value.as_object()?;
    only(change, &["type", "path", "oldText", "newText"])?;
    if change.get("type")? != "diff" {
        return None;
    }
    let old = match change.get("oldText")? {
        Value::Null => None,
        Value::String(old) => Some(old.clone()),
        _ => return None,
    };
    Some(Change {
        path: filled(change, "path")?.into(),
        old,
        new: change.get("newText")?.as_str()?.into(),
    })
}

fn filled<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a str> {
    let value = object.get(name)?.as_str()?;
    (!value.trim().is_empty()).then_some(value)
}

fn only(object: &Map<String, Value>, names: &[&str]) -> Option<()> {
    object
        .keys()
        .all(|key| names.contains(&key.as_str()))
        .then_some(())
}

/// Exactly these fields, or these and the agent's whole description.
fn described(object: &Map<String, Value>, names: &[&str]) -> Option<()> {
    if only(object, names).is_some() {
        return Some(());
    }
    let all: Vec<&str> = names.iter().copied().chain(DETAILS).collect();
    only(object, &all)?;
    let once = object.get("scope")? == "once";
    let named = filled(object, "toolCallId").is_some() && filled(object, "title").is_some();
    (once && named && object.get("rawInput")?.is_object()).then_some(())
}

/// Whether the action carries details its summary doesn't show.
pub fn detailed(approval: &Approval) -> bool {
    approval.action.get("rawInput").is_some()
}

/// Whether the request belongs to the turn on screen.
pub fn belongs(approval: &Approval, chat: &Chat) -> bool {
    approval.thread_id == chat.thread.thread_id
        && approval.turn_id == chat.thread.turn_id
        && approval.agent == chat.thread.agent
}
