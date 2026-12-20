//! Local ChatGPT login for a trusted, native Codex binary. No checkout,
//! environment executors, keychain, login RPC, user config or shell. The only
//! grant outside a private thread home is a read-only view of Codex's own
//! default login file. Lil Code never opens or serializes that file.
//!
//! Protocol baseline: openai/codex rust-v0.178.0, app-server-protocol/src/
//! protocol/v2/{thread,turn}.rs. An empty environments list disables execution.
//! Unlike thread/start, thread/resume needs an explicit settings update.

mod config;
mod launch;
#[cfg(any(target_os = "linux", test))]
mod linux;
mod login;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(test)]
mod tests;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

use super::{Peer, Task, codex::rpc};
pub(crate) use config::{key_configuration_valid, native_configuration_valid, restrict};
pub(crate) use launch::command;
pub(super) use launch::directory;
pub(super) use login::LoginView;
pub(crate) use login::probe_dir;
pub use login::recover_logins;

/// Discovery and launch must agree on whether a visible model accepts text.
pub(crate) fn text_model(model: &Value) -> Option<&str> {
    let name = model["model"].as_str()?;
    if name.is_empty()
        || name.len() > 256
        || model["hidden"] != false
        || !model["inputModalities"]
            .as_array()?
            .iter()
            .any(|s| s == "text")
    {
        return None;
    }
    Some(name)
}

fn requested_model<'a>(model: &'a Value, task: &Task) -> Option<&'a str> {
    let name = text_model(model)?;
    if !task.image_urls.is_empty()
        && !model["inputModalities"]
            .as_array()?
            .iter()
            .any(|v| v == "image")
    {
        return None;
    }
    if let Some(level) = task.effort
        && !model["supportedReasoningEfforts"]
            .as_array()?
            .iter()
            .any(|e| e["reasoningEffort"] == level.as_str())
    {
        return None;
    }
    let selected = match task.model.as_deref() {
        Some(chosen) => chosen == name,
        None => model["isDefault"] == true,
    };
    selected.then_some(name)
}

// Do not persist account/read metadata. The effective identity remains the
// device owner's currently signed-in Codex account, not a bearer credential.
pub(super) async fn select_model(io: &mut Peer, task: &Task, config: &Value) -> Result<String> {
    ensure!(
        matches!(
            task.provider,
            super::Provider::CodexLogin | super::Provider::CodexProject
        ) && native_configuration_valid(config),
        "sandbox_unavailable"
    );
    let result = rpc(io, 3, "account/read", json!({"refreshToken":false}), None).await?;
    ensure!(
        result["account"]["type"] == "chatgpt" && result["requiresOpenaiAuth"] == true,
        "reauth_required"
    );

    // No unlisted/hidden model overrides or automatic provider fallback.
    let mut cursor = Value::Null;
    for n in 20..36 {
        let mut params = json!({"modelProvider":"openai","includeHidden":false,"limit":100});
        if !cursor.is_null() {
            params["cursor"] = cursor;
        }
        let page = rpc(io, n, "model/list", params, None).await?;
        for model in page["data"].as_array().context("model_unavailable")? {
            if let Some(name) = requested_model(model, task) {
                return Ok(name.to_owned());
            }
        }
        cursor = page["nextCursor"].clone();
        if cursor
            .as_str()
            .is_none_or(|s| s.is_empty() || s.len() > 4096)
        {
            break;
        }
    }
    bail!("model_unavailable")
}

// Distinguish a provider account notification from an arbitrary RPC failure.
// Only the former can override the default failure to verify the sandbox.
#[derive(Debug, thiserror::Error)]
#[error("reauth_required")]
struct AuthenticationLost;

fn verification_error(error: anyhow::Error) -> anyhow::Error {
    if error.is::<AuthenticationLost>() {
        error
    } else {
        error.context("sandbox_unavailable")
    }
}

// Verify a live readback on start AND resume. Missing/null is not proof that
// Codex understood the experimental empty environment selector.
pub(super) async fn verify_thread(
    io: &mut Peer,
    thread: &str,
    task: &Task,
    model: &str,
) -> Result<()> {
    if task.session.is_some() && !task.project() {
        rpc(
            io,
            6,
            "thread/settings/update",
            json!({
                "threadId": thread,
                "environments": [],
                "approvalPolicy": "never",
                "sandboxPolicy": {"type": "readOnly", "networkAccess": false}
            }),
            None,
        )
        .await
        .map_err(verification_error)?;
    }
    let read = rpc(
        io,
        7,
        "thread/read",
        json!({"threadId":thread,"includeTurns":false}),
        None,
    )
    .await
    .map_err(verification_error)?;
    let live = &read["thread"];
    ensure!(
        live["id"] == thread
            && live["cwd"] == json!(task.cwd)
            && live["modelProvider"] == "openai"
            && live["model"] == model
            && live["environments"] == json!([])
            && (!task.project() || live["ephemeral"] == true),
        "sandbox_unavailable"
    );
    Ok(())
}

fn allowed_item(item: &Value, project: bool) -> bool {
    matches!(
        item["type"].as_str(),
        Some("agentMessage" | "userMessage" | "reasoning" | "contextCompaction")
    ) || (project && item["type"] == "dynamicToolCall" && item["namespace"].is_null())
}

// User text is released only after verify_thread. Callback requests are
// confined to the project tool protocol on an already verified turn.
pub(super) fn validate_frame(
    frame: &Value,
    provider: &super::Provider,
    turn: Option<lil_code_protocol::Access>,
) -> Result<()> {
    let native = provider.native();
    let project = turn.is_some_and(|access| provider.project(access));
    // Some peers include snapshots of items in the acknowledgement or
    // terminal frame, without separate item/started notifications.
    for turn in [&frame["result"]["turn"], &frame["params"]["turn"]] {
        if let Some(items) = turn.get("items") {
            ensure!(
                items
                    .as_array()
                    .is_some_and(|items| items.iter().all(|item| allowed_item(item, project))),
                "sandbox_unavailable"
            );
        }
    }
    let Some(method) = frame["method"].as_str() else {
        ensure!(frame.get("method").is_none(), "sandbox_unavailable");
        return Ok(());
    };
    let p = &frame["params"];
    match method {
        "account/updated" if native => match p.get("authMode") {
            Some(Value::String(mode)) if mode == "chatgpt" => {}
            Some(Value::Null | Value::String(_)) => bail!(AuthenticationLost),
            _ => bail!("sandbox_unavailable"),
        },
        "account/updated"
            if p["authMode"]
                .as_str()
                .is_some_and(|mode| mode != "apikey" && mode != "apiKey") =>
        {
            bail!(AuthenticationLost)
        }
        "account/login/completed" if native => bail!(AuthenticationLost),
        "account/chatgptAuthTokens/refresh" => {
            bail!(AuthenticationLost)
        }
        // Turn errors are scoped to the active thread and turn. Let
        // codex::turn match those IDs after the start acknowledgement.
        _ => {}
    }
    if project && method == "item/tool/call" {
        ensure!(
            p["namespace"].is_null() && (frame["id"].is_string() || frame["id"].is_i64()),
            "sandbox_unavailable"
        );
        return Ok(());
    }
    // Key-backed peers can ask ordinary questions. Their remaining built-in
    // callbacks are refused, never treated as executable approvals.
    if !native && frame.get("id").is_some() {
        return Ok(());
    }
    ensure!(frame.get("id").is_none(), "sandbox_unavailable");
    match method {
        "thread/settings/updated" if turn.is_some() => {
            let settings = &p["threadSettings"];
            ensure!(
                settings["environments"] == json!([])
                    && settings["sandboxPolicy"]["type"] == "readOnly"
                    && settings["sandboxPolicy"]["networkAccess"] == false
                    && settings["approvalPolicy"] == "never"
                    && settings["modelProvider"] == "openai",
                "sandbox_unavailable"
            );
        }
        "item/started" | "item/completed" => {
            ensure!(allowed_item(&p["item"], project), "sandbox_unavailable")
        }
        "item/agentMessage/delta"
        | "item/reasoning/summaryTextDelta"
        | "item/reasoning/summaryPartAdded"
        | "item/reasoning/textDelta" => {}
        "turn/diff/updated" => bail!("sandbox_unavailable"),
        "turn/plan/updated" if native => bail!("sandbox_unavailable"),
        _ if method.starts_with("item/") || method.starts_with("hook/") => {
            bail!("sandbox_unavailable")
        }
        _ => {}
    }
    Ok(())
}
