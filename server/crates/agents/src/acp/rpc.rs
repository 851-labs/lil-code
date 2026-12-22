//! Keep processing incoming messages while the user reviews a tool request.
//! A withdrawal or tool update has priority over an answer ready at the same time.
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

use futures_util::future::BoxFuture;

use super::{Binding, Policy, updates};
use crate::{Interrupted, Peer, Task, tools::Tools};

pub(super) struct Rpc<'a> {
    pub(super) io: &'a mut Peer,
    pub(super) policy: &'a dyn Policy,
    pub(super) last_id: &'a mut u32,
}

impl Rpc<'_> {
    pub(super) async fn call(
        &mut self,
        method: &str,
        params: Value,
        live: Option<(&Binding, &Task)>,
    ) -> Result<Value> {
        let id = self.last_id.checked_add(1).context("acp_id_exhausted")?;
        *self.last_id = id;
        let io = &mut *self.io;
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
                        let choice = if answer? { ask.allow_once } else { ask.reject_once };
                        io.send(decision(&ask.id, Some(choice))).await?;
                        pending = None;
                        continue;
                    }
                },
            };
            ensure!(msg["jsonrpc"] == "2.0", "invalid_acp_envelope");
            let Some(name) = msg.get("method") else {
                let result = response(io, self.policy, id, method, &msg, &mut pending).await?;
                if let Some(expected) = params.get("sessionId") {
                    ensure!(
                        result
                            .get("sessionId")
                            .is_none_or(|actual| actual == expected),
                        "resume_mismatch"
                    );
                }
                return Ok(result);
            };
            let name = name.as_str().context("invalid_acp_method")?;
            ensure!(
                msg.get("result").is_none() && msg.get("error").is_none(),
                "invalid_acp_method"
            );
            let params = &msg["params"];
            let active = live.filter(|(binding, _)| params["sessionId"] == binding.id);
            if let Some(key) = msg.get("id") {
                request(
                    io,
                    self.policy,
                    key,
                    name,
                    params,
                    active.map(|(_, task)| task),
                    &mut pending,
                )
                .await?;
            } else if name == "$/cancel_request"
                && pending
                    .as_ref()
                    .is_some_and(|p| p.id == params["requestId"])
            {
                pending = None;
                io.send(decision(&params["requestId"], None)).await?;
            } else if let Some((binding, _)) = active
                && name == "session/update"
            {
                let update = &params["update"];
                if let Some(rejection) = invalidate_tool(&mut pending, update) {
                    io.send(rejection).await?;
                }
                if update["sessionUpdate"] == "config_option_update" {
                    binding.selection.confirm(update)?;
                }
                updates::apply(io, &mut tools, update).await?;
            }
        }
    }
}

async fn response(
    io: &mut Peer,
    policy: &dyn Policy,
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
        return Err(request_error(policy, method, error));
    }
    ensure!(msg["result"].is_object(), "invalid_acp_result");
    Ok(msg["result"].clone())
}

pub(super) fn request_error(policy: &dyn Policy, method: &str, error: &Value) -> anyhow::Error {
    let code = match error["code"].as_i64() {
        Some(-32000) => "reauth_required",
        Some(-32800) => return Interrupted.into(),
        Some(-32603) if method == "session/prompt" => policy
            .prompt_error(&error["data"])
            .unwrap_or("acp_request_failed"),
        _ if matches!(method, "session/resume" | "session/load") => "resume_unavailable",
        _ => "acp_request_failed",
    };
    anyhow!(code)
}

async fn request(
    io: &mut Peer,
    policy: &dyn Policy,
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
        && task.writable_checkout()
        && pending.is_none()
        && let Some(permission) = policy.permission(params, &task.cwd)
    {
        let tool_id = permission.preview["toolCallId"]
            .as_str()
            .context("invalid_tool_call")?
            .to_owned();
        *pending = Some(Pending {
            id: key.clone(),
            tool_id,
            allow_once: permission.allow_once,
            reject_once: permission.reject_once,
            answer: io.approve(permission.preview),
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

pub(super) fn decision(id: &Value, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(id) => json!({"outcome":"selected","optionId":id}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
}

pub(super) struct Pending {
    pub(super) id: Value,
    pub(super) tool_id: String,
    pub(super) allow_once: &'static str,
    pub(super) reject_once: &'static str,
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
