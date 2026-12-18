//! Keep processing incoming messages while the user reviews a tool request.
//! A withdrawal or tool update has priority over an answer ready at the same time.
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

use super::{
    permissions::{Pending, action, decision, invalidate_tool},
    updates,
};
use crate::threads::interaction::Tools;
use crate::worker::{Interrupted, Peer, Task};

pub(super) async fn call(
    io: &mut Peer,
    id: u32,
    method: &str,
    params: Value,
    live: Option<(&str, &Task)>,
) -> Result<Value> {
    io.send(json!({"jsonrpc":"2.0","method":method,"id":id,"params":params}))
        .await?;
    let mut pending: Option<Pending> = None;
    let mut tools = Tools::default();
    loop {
        let msg = match &mut pending {
            None => io.recv().await?,
            Some(ask) => tokio::select! {
                biased;
                incoming = io.recv() => incoming?,
                answer = &mut ask.answer => {
                    io.send(decision(&ask.id, Some(answer?))).await?;
                    pending = None;
                    continue;
                }
            },
        };
        ensure!(msg["jsonrpc"] == "2.0", "invalid_acp_envelope");
        let Some(name) = msg.get("method") else {
            return response(io, id, method, &msg, &mut pending).await;
        };
        let name = name.as_str().context("invalid_acp_method")?;
        ensure!(
            msg.get("result").is_none() && msg.get("error").is_none(),
            "invalid_acp_method"
        );
        let params = &msg["params"];
        let active = live
            .filter(|(session, _)| params["sessionId"] == *session)
            .map(|(_, task)| task);
        if let Some(key) = msg.get("id") {
            request(io, key, name, params, active, &mut pending).await?;
        } else if name == "$/cancel_request"
            && pending
                .as_ref()
                .is_some_and(|p| p.id == params["requestId"])
        {
            pending = None;
            io.send(decision(&params["requestId"], None)).await?;
        } else if active.is_some() && name == "session/update" {
            let update = &params["update"];
            if let Some(rejection) = invalidate_tool(&mut pending, update) {
                io.send(rejection).await?;
            }
            updates::apply(io, &mut tools, update).await?;
        }
    }
}

async fn response(
    io: &mut Peer,
    id: u32,
    method: &str,
    msg: &Value,
    pending: &mut Option<Pending>,
) -> Result<Value> {
    ensure!(
        msg["id"] == id && msg.get("result").is_some() != msg.get("error").is_some(),
        "unexpected_acp_response"
    );
    if let Some(pending_id) = pending.take().map(|ask| ask.id) {
        io.send(decision(&pending_id, None)).await?;
    }
    if let Some(error) = msg.get("error") {
        return Err(request_error(method, error));
    }
    ensure!(msg["result"].is_object(), "invalid_acp_result");
    Ok(msg["result"].clone())
}

pub(super) fn request_error(method: &str, error: &Value) -> anyhow::Error {
    // OpenCode wraps session failures in ACP internal errors. A status like
    // 429 can mean either a temporary throttle or an exhausted budget. Use
    // only the typed session error and never forward provider messages.
    let data = &error["data"];
    let code = match error["code"].as_i64() {
        Some(-32000) => "reauth_required",
        Some(-32800) => return Interrupted.into(),
        Some(-32603) if method == "session/prompt" && data["service"] == "session" => {
            match data["errorName"].as_str() {
                Some("provider.rate-limit") => "rate_limited",
                Some("provider.timeout") => "timeout",
                Some(
                    "provider.quota"
                    | "provider.chatgpt-limit"
                    | "provider.chatgpt-workspace-limit"
                    | "provider.free-limit"
                    | "provider.budget-limit"
                    | "provider.model-budget-limit"
                    | "provider.go-limit",
                ) => "usage_limit",
                _ => "acp_request_failed",
            }
        }
        _ if matches!(method, "session/resume" | "session/load") => "resume_unavailable",
        _ => "acp_request_failed",
    };
    anyhow!(code)
}

async fn request(
    io: &mut Peer,
    key: &Value,
    name: &str,
    params: &Value,
    active: Option<&Task>,
    pending: &mut Option<Pending>,
) -> Result<()> {
    ensure!(key.is_string() || key.is_i64(), "invalid_acp_request_id");
    ensure!(
        pending.as_ref().is_none_or(|p| p.id != *key),
        "duplicate_acp_request_id"
    );
    if name != "session/request_permission" {
        return io
            .send(json!({
                "jsonrpc":"2.0","id":key,"error":{"code":-32601,"message":"Method not found"}
            }))
            .await;
    }
    if let Some(task) = active
        && task.edit
        && pending.is_none()
        && let Some(action) = action(params, &task.cwd)
    {
        *pending = Some(Pending {
            id: key.clone(),
            tool_id: action["toolCallId"]
                .as_str()
                .context("invalid_tool_call")?
                .to_owned(),
            answer: Box::pin(io.approve(action)),
        });
        return Ok(());
    }

    // A second request for this call invalidates the first even
    // if its JSON-RPC request ID or available choices changed.
    if active.is_some()
        && let Some(rejection) = invalidate_tool(pending, &params["toolCall"])
    {
        io.send(rejection).await?;
    }
    io.send(decision(key, None)).await
}
