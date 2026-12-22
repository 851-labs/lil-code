//! OpenCode v2 launch restrictions and the provider-specific parts of ACP.

mod permissions;
#[cfg(test)]
mod tests;

use std::path::Path;

use anyhow::Result;
use lil_code_protocol::Access;
use serde_json::{Value, json};

use crate::{Peer, Task, acp};

/// OpenCode v2 applies ordered permissions. Turn off checkout-supplied
/// configuration and limit tools to reading the project and once-only edits.
/// These provider settings supplement the OS sandbox.
pub(super) fn configure(command: &mut tokio::process::Command, access: Access, key: &str) {
    let read = if access == Access::None {
        "deny"
    } else {
        "allow"
    };
    let edit = access == Access::Edit;
    let mut rules = Vec::new();
    for (action, effect) in [
        ("*", "deny"),
        ("read", read),
        ("glob", read),
        ("grep", read),
        ("external_directory", "deny"),
        ("shell", if edit { "ask" } else { "deny" }),
        ("edit", if edit { "ask" } else { "deny" }),
    ] {
        rules.push(json!({"action":action,"resource":"*","effect":effect}));
    }
    command
        .env("OPENAI_API_KEY", key)
        .env("OPENCODE_DISABLE_PROJECT_CONFIG", "1")
        .env("OPENCODE_DISABLE_CLAUDE_CODE", "1")
        .env("OPENCODE_DISABLE_AUTOUPDATE", "1")
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env(
            "OPENCODE_CONFIG_CONTENT",
            json!({
                // Lil Code already keeps the thread summary. A separate OpenCode
                // title request could send the prompt to another, unselected model.
                "agents":{"title":{"disabled":true}},
                "automations":false,"snapshots":false,"permissions":rules
            })
            .to_string(),
        );
}

pub(super) async fn run(io: &mut Peer, task: &Task) -> Result<()> {
    acp::Session::default().turn(io, task).await
}

pub(super) struct OpenCode;

impl acp::Policy for OpenCode {
    // The launcher supplies only an OpenAI key. Never accept a default
    // from another provider, even when the model picker advertises one.
    fn allows_model(&self, model: &str) -> bool {
        model
            .strip_prefix("openai/")
            .is_some_and(|id| !id.trim().is_empty())
    }

    fn permission(&self, request: &Value, cwd: &Path) -> Option<acp::Permission> {
        Some(acp::Permission {
            preview: permissions::action(request, cwd)?,
            allow_once: "once",
            reject_once: "reject",
        })
    }

    fn prompt_error(&self, data: &Value) -> Option<&'static str> {
        // HTTP 429 alone can mean throttling or an exhausted budget. Use
        // only the typed session error and never forward provider messages.
        if data["service"] != "session" {
            return None;
        }
        match data["errorName"].as_str()? {
            "provider.rate-limit" => Some("rate_limited"),
            "provider.timeout" => Some("timeout"),
            "provider.quota"
            | "provider.chatgpt-limit"
            | "provider.chatgpt-workspace-limit"
            | "provider.free-limit"
            | "provider.budget-limit"
            | "provider.model-budget-limit"
            | "provider.go-limit" => Some("usage_limit"),
            _ => None,
        }
    }
}
