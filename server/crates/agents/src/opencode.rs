//! One ACP v1 connection per turn. OpenCode keeps the native conversation.
//! Only messages between sending session/prompt and receiving its reply are live.

mod permissions;
mod rpc;
#[cfg(test)]
mod tests;
mod updates;

use anyhow::{Context, Result, bail, ensure};
use lil_code_protocol::Access;
use serde_json::{Value, json};

use super::{Event, Interrupted, Peer, Task};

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
    let state = open_session(io, task).await?;
    let session = session_id(task.session.as_deref(), &state)?;
    io.event(Event::Session(session.to_owned())).await?;
    select_model(io, session, &state, task.model.as_deref()).await?;

    let result = rpc::call(
        io,
        4,
        "session/prompt",
        json!({
            "sessionId":session,"prompt":[{"type":"text","text":task.prompt}]
        }),
        Some((session, task)),
    )
    .await?;
    match result["stopReason"].as_str() {
        Some("end_turn") => Ok(()),
        Some("cancelled") => Err(Interrupted.into()),
        _ => bail!("incomplete_prompt"),
    }
}

async fn open_session(io: &mut Peer, task: &Task) -> Result<Value> {
    let init = rpc::call(
        io,
        1,
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientInfo": {"name":"lil-code","version":env!("CARGO_PKG_VERSION")},
            "clientCapabilities": {}
        }),
        None,
    )
    .await?;
    ensure!(init["protocolVersion"] == 1, "unsupported_acp_version");

    let mut setup = json!({"cwd":task.cwd, "mcpServers":[]});
    let method = match task.session.as_deref() {
        Some(session) => {
            setup["sessionId"] = json!(session);
            resume_method(&init["agentCapabilities"])?
        }
        None => "session/new",
    };
    rpc::call(io, 2, method, setup, None).await
}

fn session_id<'a>(saved: Option<&'a str>, state: &'a Value) -> Result<&'a str> {
    let session = match saved {
        Some(saved) => {
            ensure!(
                state.get("sessionId").is_none_or(|id| id == saved),
                "resume_mismatch"
            );
            saved
        }
        None => state["sessionId"].as_str().context("missing_session")?,
    };
    ensure!(
        !session.is_empty() && session.len() <= 512,
        "invalid_session"
    );
    Ok(session)
}

fn resume_method(capabilities: &Value) -> Result<&'static str> {
    if capabilities["sessionCapabilities"]["resume"].is_object() {
        Ok("session/resume")
    } else if capabilities["loadSession"] == true {
        Ok("session/load")
    } else {
        bail!("resume_unavailable")
    }
}

// The supervisor supplies only an OpenAI key. Reject implicit selections
// from any unrelated provider before accepting the user's prompt.
async fn select_model(
    io: &mut Peer,
    session: &str,
    state: &Value,
    requested: Option<&str>,
) -> Result<()> {
    let selection = model_option(state)?;
    let model = requested
        .or_else(|| selection["currentValue"].as_str())
        .context("model_unavailable")?;
    ensure!(
        model
            .strip_prefix("openai/")
            .is_some_and(|id| !id.trim().is_empty()),
        "model_unavailable"
    );
    if selection["currentValue"] != model {
        ensure!(
            has_choice(&selection["options"], model),
            "model_unavailable"
        );
        let config_id = selection["id"].as_str().context("missing_model_setting")?;
        let changed = rpc::call(
            io,
            3,
            "session/set_config_option",
            json!({
                "sessionId":session,"configId":config_id,"value":model
            }),
            None,
        )
        .await?;
        ensure!(
            model_option(&changed)?["currentValue"] == model,
            "model_unavailable"
        );
    }
    Ok(())
}

fn model_option(state: &Value) -> Result<&Value> {
    state["configOptions"]
        .as_array()
        .and_then(|options| {
            options
                .iter()
                .find(|o| o["type"] == "select" && (o["category"] == "model" || o["id"] == "model"))
        })
        .context("model_unavailable")
}

fn has_choice(options: &Value, model: &str) -> bool {
    options.as_array().is_some_and(|choices| {
        choices
            .iter()
            .any(|choice| choice["value"] == model || has_choice(&choice["options"], model))
    })
}
