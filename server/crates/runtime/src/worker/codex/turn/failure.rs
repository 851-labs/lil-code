//! Map only the structured Codex v2 TurnError discriminants. Provider messages,
//! details and unrecognized object fields never become public error codes.
//! openai/codex rust-v0.178.0, app-server-protocol/schema/typescript/v2/CodexErrorInfo.ts
#[cfg(test)]
mod tests;

use crate::worker::Interrupted;
use anyhow::{Result, bail};
use serde_json::Value;

fn classify(info: &Value) -> Option<&'static str> {
    match info.as_str() {
        Some("unauthorized") => Some("reauth_required"),
        Some("modelNotFound") => Some("model_unavailable"),
        Some("rateLimitExceeded") => Some("rate_limited"),
        Some(
            "usageLimitExceeded"
            | "sessionBudgetExceeded"
            | "apiKeySpendLimitExceeded"
            | "projectSpendLimitExceeded"
            | "organizationSpendLimitExceeded"
            | "gatewaySpendLimitExceeded",
        ) => Some("usage_limit"),
        Some(_) => None,
        None => http_failure(info),
    }
}

fn http_failure(info: &Value) -> Option<&'static str> {
    let fields = info.as_object()?;
    if fields.len() != 1 {
        return None;
    }
    let (kind, detail) = fields.iter().next()?;
    if !matches!(
        kind.as_str(),
        "httpConnectionFailed"
            | "responseStreamConnectionFailed"
            | "responseStreamDisconnected"
            | "responseTooManyFailedAttempts"
    ) {
        return None;
    }
    match detail["httpStatusCode"].as_u64()? {
        401 => Some("reauth_required"),
        429 => Some("rate_limited"),
        408 | 504 => Some("timeout"),
        _ => None,
    }
}

/// A matching notification is a hint only. In particular an internal retry
/// keeps the turn active and must not poison a later terminal result.
pub(super) fn reported(params: &Value) -> Option<&'static str> {
    if params["willRetry"] != false {
        return None;
    }
    classify(&params["error"]["codexErrorInfo"])
}

pub(super) fn outcome(turn: &Value, reported: Option<&'static str>) -> Result<()> {
    match turn["status"].as_str() {
        Some("completed") => Ok(()),
        Some("interrupted") => Err(Interrupted.into()),
        Some("failed") => {
            // The terminal frame is authoritative. Some peers omit its code
            // after delivering the structured error as a notification.
            let info = &turn["error"]["codexErrorInfo"];
            let code = if info.is_null() {
                reported
            } else {
                classify(info)
            };
            bail!(code.unwrap_or("worker_failed"))
        }
        _ => bail!("Codex turn ended unexpectedly"),
    }
}
