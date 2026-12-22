//! Keep request IDs unique across turns, including config and policy checks.
//! Server callbacks have a separate ID space and may arrive before a reply.
use super::{MAX_PENDING, Peer, native_codex, requests};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::VecDeque;

#[derive(Debug, thiserror::Error)]
#[error("resume_unavailable")]
pub(crate) struct ResumeUnavailable;

// Slots 1 through 7 are fixed and 20 through 35 are model list pages.
// Never let the previous turn's reply acknowledge the next prompt.
#[derive(Clone, Copy, Default)]
pub(crate) struct Rpc(u64);

impl Rpc {
    pub(super) fn reserve(&mut self) -> Result<Self> {
        // Bound the native IDs retained for replay checks. Normal worker
        // rotation happens well before this defensive limit.
        ensure!(self.0 < 4096 * 64, "Codex worker turn limit");
        let reserved = *self;
        self.0 += 64;
        Ok(reserved)
    }

    pub(super) fn first(self) -> bool {
        self.0 == 0
    }
}

// Credentials are scoped to this stdio process. A signed-out account update
// is expected during initialization, but cannot be ignored after login.
pub(super) fn check_account(frame: &Value, signed_in: bool) -> Result<()> {
    if frame.get("id").is_some() {
        return Ok(());
    }
    let params = &frame["params"];
    match frame["method"].as_str() {
        Some("account/login/completed") => match params["success"].as_bool() {
            Some(true) => {}
            Some(false) => bail!("reauth_required"),
            None => bail!("Malformed Codex login event"),
        },
        Some("account/updated")
            if signed_in && params.get("authMode").is_some_and(Value::is_null) =>
        {
            bail!("reauth_required")
        }
        _ => {}
    }
    Ok(())
}

// A native request ID can be a string or a number and can also happen to be
// equal to one of our own RPC IDs. Check for a method before matching a reply.
impl Rpc {
    pub(crate) async fn call(
        self,
        io: &mut Peer,
        n: u64,
        method: &str,
        params: Value,
        mut early: Option<&mut VecDeque<Value>>,
    ) -> Result<Value> {
        let n = self.0 + n;
        io.send(json!({"id":n,"method":method,"params":params}))
            .await?;
        let signed_in = !self.first()
            || matches!(
                method,
                "thread/start"
                    | "thread/resume"
                    | "thread/settings/update"
                    | "thread/read"
                    | "turn/start"
            );
        // Codex acknowledges the key before refreshing session policy. Wait
        // for the matching completion too, or the refresh may revoke a newly
        // created isolated thread (account_processor.rs, rust-v0.179.0).
        let mut awaiting_login = method == "account/login/start";
        let mut acknowledged = None;
        let mut bytes = 0;
        loop {
            let frame = io.recv().await?;
            native_codex::validate_frame(
                &frame,
                &io.provider,
                early.is_some().then_some(io.access),
            )?;
            if frame.get("method").is_none() {
                ensure!(frame["id"] == n, "Unexpected Codex request ID");
                if frame["error"]["code"] == -32000 && method == "account/login/start" {
                    bail!("reauth_required");
                }
                // A saved thread can disappear for either login mode. Never
                // replace a rejected resume with a fresh provider session.
                if matches!(method, "thread/resume" | "thread/settings/update")
                    && frame["error"]["code"] == -32602
                    && frame.get("result").is_none()
                {
                    bail!(ResumeUnavailable);
                }
                ensure!(
                    frame.get("error").is_none() && frame["result"].is_object(),
                    "Unexpected or failed Codex response"
                );
                if !awaiting_login {
                    return Ok(frame["result"].clone());
                }
                ensure!(acknowledged.is_none(), "Duplicate Codex login response");
                ensure!(
                    frame["result"]["type"] == "apiKey",
                    "Unexpected Codex login type"
                );
                acknowledged = Some(frame["result"].clone());
                continue;
            }
            check_account(&frame, signed_in || acknowledged.is_some())?;
            if early.is_none()
                && frame["method"] == "thread/closed"
                && (!io.provider.project(io.access)
                    || params
                        .get("threadId")
                        .is_some_and(|thread| *thread == frame["params"]["threadId"]))
            {
                bail!(ResumeUnavailable);
            }
            if frame["method"] == "account/login/completed" && frame.get("id").is_none() {
                ensure!(
                    awaiting_login
                        && frame["params"]["loginId"].is_null()
                        && frame["params"]["error"].is_null(),
                    "Unexpected Codex login completion"
                );
                awaiting_login = false;
                if let Some(result) = acknowledged {
                    return Ok(result);
                }
                continue;
            }
            if let Some(queue) = &mut early {
                // A turn's output can precede the acknowledgement containing its
                // real ID. Never surface or approve these frames until matched.
                bytes += serde_json::to_vec(&frame)?.len();
                ensure!(
                    bytes <= MAX_PENDING && queue.len() < 512,
                    "Codex pre-ack backlog exceeded"
                );
                queue.push_back(frame);
            } else if frame.get("id").is_some() {
                io.send(requests::refuse(&frame)).await?;
            }
        }
    }
}
