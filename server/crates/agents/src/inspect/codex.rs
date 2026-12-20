//! Codex native diagnostics. A read-only account check precedes the model
//! catalog and optional usage summaries. No login or turn is started.

use anyhow::{Context, ensure};
use lil_code_protocol::{AgentInspection, AgentLimit, AgentModel, AgentUsage};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    time::timeout,
};
use zeroize::Zeroizing;

use super::process::Session;
use crate::native_codex;

const MAX_RESPONSE_BYTES: u64 = 2 * 1024 * 1024;
const USAGE_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) async fn check_login(
    path: &Path,
    profile: &Path,
    include_usage: bool,
    out: &mut AgentInspection,
) -> anyhow::Result<bool> {
    let probe = native_codex::probe_dir(profile)?;
    let mut session = Session::spawn_in(probe, Stdio::piped(), |root, cwd| {
        native_codex::command(path, &root.join("home"), cwd, true)
    })?;
    let mut rpc = Rpc {
        input: session.child.stdin.take().context("Missing input")?,
        output: BufReader::new(session.child.stdout.take().context("Missing output")?),
        remaining: MAX_RESPONSE_BYTES,
        id: 0,
    };
    if !rpc.authenticated(&session.cwd).await? {
        return Ok(false);
    }
    rpc.load_models(out).await?;
    if include_usage {
        rpc.load_usage(out).await;
    }
    Ok(true)
}

/// Short, sequential JSON-RPC exchange. Bound total bytes, page count and
/// elapsed time, including unsolicited notifications. No server requests,
/// tool dispatch, login, refresh, thread or turn operations.
struct Rpc {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    remaining: u64,
    id: u32,
}

impl Rpc {
    async fn send(&mut self, value: Value) -> anyhow::Result<()> {
        let mut frame = serde_json::to_vec(&value)?;
        frame.push(b'\n');
        self.input.write_all(&frame).await?;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.id += 1;
        let mut message = json!({"id": self.id, "method": method});
        if !params.is_null() {
            message["params"] = params;
        }
        self.send(message).await?;
        loop {
            let mut bytes = Zeroizing::new(Vec::new());
            let n = (&mut self.output)
                .take(self.remaining)
                .read_until(b'\n', &mut bytes)
                .await?;
            ensure!(bytes.last() == Some(&b'\n'));
            self.remaining -= n as u64;
            let mut msg: Value = serde_json::from_slice(&bytes)?;
            if msg.get("method").is_some() {
                ensure!(msg.get("id").is_none());
                continue;
            }
            ensure!(
                msg["id"] == self.id && msg.get("error").is_none() && msg["result"].is_object()
            );
            return Ok(msg["result"].take());
        }
    }

    async fn authenticated(&mut self, cwd: &Path) -> anyhow::Result<bool> {
        let params = json!({
            "clientInfo": {
                "name": "lil_code",
                "title": "Lil Code",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {"experimentalApi": true}
        });
        self.request("initialize", params).await?;
        self.send(json!({"method": "initialized", "params": {}}))
            .await?;
        let config = self.request("config/read", json!({"cwd": cwd})).await?;
        ensure!(native_codex::native_configuration_valid(&config));
        let login = self
            .request("account/read", json!({"refreshToken": false}))
            .await?;
        Ok(login["account"]["type"] == "chatgpt" && login["requiresOpenaiAuth"] == true)
    }

    async fn load_models(&mut self, out: &mut AgentInspection) -> anyhow::Result<()> {
        let mut params = json!({"modelProvider": "openai", "includeHidden": false, "limit": 100});
        for _ in 0..5 {
            let mut page = self.request("model/list", params.clone()).await?;
            let entries = page["data"].as_array().context("Missing model list")?;
            ensure!(entries.len() <= 100);
            for model in entries.iter().filter_map(parse_model) {
                if !out.models.iter().any(|m| m.id == model.id) {
                    out.models.push(model);
                }
            }
            if page["nextCursor"].is_null() {
                break;
            }
            ensure!(
                page["nextCursor"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 4096)
            );
            params["cursor"] = page["nextCursor"].take();
        }
        Ok(())
    }

    async fn load_usage(&mut self, out: &mut AgentInspection) {
        // Older versions or some accounts may not expose quotas or token usage.
        // A failed optional call does not invalidate a verified login.
        let _ = timeout(USAGE_TIMEOUT, async {
            if let Ok(data) = self.request("account/rateLimits/read", Value::Null).await {
                out.limits = parse_limits(&data);
            }
            if let Ok(data) = self.request("account/usage/read", Value::Null).await {
                out.usage = parse_usage(&data);
            }
        })
        .await;
    }
}

pub(super) fn parse_model(entry: &Value) -> Option<AgentModel> {
    let id = native_codex::text_model(entry)?;
    if id.len() > 96
        || !(id.starts_with("gpt-")
            || id.starts_with("codex-")
            || id.starts_with('o') && id.as_bytes().get(1).is_some_and(u8::is_ascii_digit))
        || !id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_')
        })
    {
        return None;
    }
    let mut efforts: Vec<String> = vec![];
    if let Some(options) = entry["supportedReasoningEfforts"].as_array() {
        for option in options {
            if let Some(level @ ("none" | "minimal" | "low" | "medium" | "high" | "xhigh")) =
                option["reasoningEffort"].as_str()
                && !efforts.iter().any(|e| e == level)
            {
                efforts.push(level.into());
            }
        }
    }
    Some(AgentModel {
        id: id.into(),
        input_modalities: ["text", "image"]
            .into_iter()
            .filter(|kind| {
                entry["inputModalities"]
                    .as_array()
                    .is_some_and(|values| values.iter().any(|v| v == *kind))
            })
            .map(str::to_owned)
            .collect(),
        default: entry["isDefault"].as_bool(),
        default_reasoning_effort: efforts
            .iter()
            .find(|e| entry["defaultReasoningEffort"] == **e)
            .cloned(),
        reasoning_efforts: efforts,
    })
}

pub(super) fn parse_limits(data: &Value) -> Vec<AgentLimit> {
    let limits = if data["rateLimitsByLimitId"]["codex"].is_object() {
        &data["rateLimitsByLimitId"]["codex"]
    } else {
        &data["rateLimits"]
    };
    ["primary", "secondary"]
        .into_iter()
        .filter_map(|window| {
            let value = &limits[window];
            let used = value["usedPercent"].as_f64()?;
            (0.0..=100.0).contains(&used).then(|| AgentLimit {
                window: window.into(),
                used_percent: used,
                window_duration_mins: value["windowDurationMins"].as_u64().filter(|m| *m > 0),
                resets_at: value["resetsAt"].as_u64(),
            })
        })
        .collect()
}

pub(super) fn parse_usage(data: &Value) -> Option<AgentUsage> {
    let lifetime_tokens = data["summary"]["lifetimeTokens"].as_u64();
    let peak_daily_tokens = data["summary"]["peakDailyTokens"].as_u64();
    (lifetime_tokens.is_some() || peak_daily_tokens.is_some()).then_some(AgentUsage {
        lifetime_tokens,
        peak_daily_tokens,
    })
}
