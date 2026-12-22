//! Decode a single restricted Claude response. Only text for the current
//! session can reach the transcript. The CLI may repeat it in several frames.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Child,
    time::timeout,
};

use super::project::Tools;

const MAX_FRAME_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;
const EXIT_TIMEOUT: Duration = Duration::from_secs(10);

pub(super) fn request(prompt: &str, session: &str) -> Value {
    json!({
        "type": "user",
        "session_id": session,
        "parent_tool_use_id": null,
        "message": {"role": "user", "content": prompt}
    })
}

pub(super) async fn turn(io: &mut crate::Peer, prompt: &str, session: &str) -> Result<()> {
    io.send(request(prompt, session)).await?;
    let mut reply = Reply::new(Some(session));
    loop {
        let frame = io.recv().await?;
        if reply.handle(&frame, &mut |text| {
            io.visible = true;
            io.output.emit(crate::Event::Text(text))
        })? {
            return Ok(());
        }
    }
}

pub(super) async fn exchange(
    child: &mut Child,
    prompt: &str,
    mut emit: impl FnMut(String) -> Result<()>,
) -> Result<()> {
    let mut line = serde_json::to_vec(&request(prompt, ""))?;
    line.push(b'\n');
    child
        .stdin
        .take()
        .context("Missing Claude stdin")?
        .write_all(&line)
        .await?;
    let mut reader = BufReader::new(child.stdout.take().context("Missing Claude stdout")?);
    let mut reply = Reply::default();
    let mut data = Vec::new();
    loop {
        data.clear();
        (&mut reader)
            .take(MAX_FRAME_BYTES)
            .read_until(b'\n', &mut data)
            .await?;
        if data.last() != Some(&b'\n') {
            // A closed pipe may leave a partial final frame. Never decode
            // or display it. Hitting the frame limit is a protocol error.
            if data.len() < MAX_FRAME_BYTES as usize
                && !reply.text.is_empty()
                && !reply.awaiting_error_status
            {
                return Err(crate::Interrupted.into());
            }
            bail!("Invalid Claude response");
        }
        let frame = serde_json::from_slice(&data)?;
        if reply.handle(&frame, &mut emit)? {
            break;
        }
    }
    wait(child).await
}

pub(super) async fn wait(child: &mut Child) -> Result<()> {
    let exit = timeout(EXIT_TIMEOUT, child.wait())
        .await
        .context("timeout")??;
    ensure!(exit.success(), "Claude failed after result");
    Ok(())
}

#[derive(Default)]
pub(super) struct Reply {
    session: Option<String>,
    initialized: bool,
    text: String,
    bytes: usize,
    rejected_window: bool,
    awaiting_error_status: bool,
}

impl Reply {
    // The CLI sends a fresh system.init after each stream-json input. A
    // known process ID alone never authorizes text or tools for a new turn.
    pub(super) fn new(session: Option<&str>) -> Self {
        Self {
            session: session.map(str::to_owned),
            ..Self::default()
        }
    }

    pub(super) fn handle(
        &mut self,
        frame: &Value,
        emit: &mut impl FnMut(String) -> Result<()>,
    ) -> Result<bool> {
        self.receive(frame, emit, None)
    }

    pub(super) fn receive(
        &mut self,
        frame: &Value,
        emit: &mut impl FnMut(String) -> Result<()>,
        project: Option<&mut Tools>,
    ) -> Result<bool> {
        let kind = frame["type"].as_str().context("Missing Claude event")?;
        ensure!(
            frame["parent_tool_use_id"].is_null()
                && frame["agent_id"].is_null()
                && self
                    .session
                    .as_deref()
                    .is_none_or(|id| frame["session_id"] == id),
            "Unexpected Claude session"
        );
        if kind == "system" && frame["subtype"] == "init" {
            self.initialize(frame, project)?;
            return Ok(false);
        }
        if kind == "system" && frame["subtype"] != "permission_denied" {
            return Ok(false);
        }
        ensure!(self.initialized, "Unexpected Claude session");
        ensure!(
            !self.awaiting_error_status || matches!(kind, "result" | "rate_limit_event"),
            "Claude request failed"
        );
        if let Some(tools) = project {
            if kind == "stream_event" && frame["event"]["type"] == "message_start" {
                // The CLI emits a fresh sequence of text after each tool result.
                // The output budget still spans the entire turn.
                self.text.clear();
            }
            if tools.observe(frame)? {
                return Ok(false);
            }
        }
        match kind {
            "rate_limit_event" => {
                self.rejected_window = rejected_usage_window(&frame["rate_limit_info"]);
            }
            "stream_event" => self.stream_event(&frame["event"], emit)?,
            "assistant" if !frame["error"].is_null() => self.assistant_error(frame)?,
            "assistant" => self.confirm(&assistant_text(frame)?, emit)?,
            "result" => {
                self.confirm(self.result_text(frame)?, emit)?;
                return Ok(true);
            }
            _ => bail!("Unexpected Claude event"),
        }
        Ok(false)
    }

    fn rate_failure(&self) -> &'static str {
        if self.rejected_window {
            "usage_limit"
        } else {
            "rate_limited"
        }
    }

    // SDKAssistantMessage.error and SDKResultMessage.api_error_status are
    // structured. Never publish or interpret diagnostic content as a reply.
    // https://code.claude.com/docs/en/agent-sdk/typescript#sdkassistantmessage
    fn assistant_error(&mut self, frame: &Value) -> Result<()> {
        match frame["error"].as_str() {
            Some("authentication_failed" | "authentication_error" | "invalid_api_key") => {
                bail!("reauth_required")
            }
            Some("rate_limit") => bail!(self.rate_failure()),
            // The terminal status distinguishes e.g. a 504 from other 5xx.
            Some("server_error" | "unknown") => self.awaiting_error_status = true,
            _ => bail!("Claude request failed"),
        }
        Ok(())
    }

    fn result_text<'a>(&self, frame: &'a Value) -> Result<&'a str> {
        // A success envelope may still end in an API error. Never use the
        // result string, errors list or prior retry notices to classify it.
        ensure!(frame["subtype"] == "success", "Incomplete Claude result");
        if frame["is_error"] == true {
            match frame["api_error_status"].as_u64() {
                Some(401) => bail!("reauth_required"),
                Some(429) => bail!(self.rate_failure()),
                Some(408 | 504) => bail!("timeout"),
                _ => bail!("Incomplete Claude result"),
            }
        }
        ensure!(
            !self.awaiting_error_status
                && frame["is_error"] == false
                && frame["api_error_status"].is_null()
                && frame["error"].is_null()
                && matches!(
                    frame["stop_reason"].as_str(),
                    Some("end_turn" | "stop_sequence") | None
                )
                && (frame["permission_denials"].is_null()
                    || frame["permission_denials"] == json!([])),
            "Incomplete Claude result"
        );
        frame["result"]
            .as_str()
            .filter(|s| !s.is_empty())
            .context("Empty Claude result")
    }

    fn initialize(&mut self, frame: &Value, project: Option<&mut Tools>) -> Result<()> {
        ensure!(
            !self.initialized && frame["permissionMode"] == "dontAsk",
            "sandbox_unavailable"
        );
        if let Some(tools) = project {
            tools.initialize(frame)?;
        } else {
            ensure!(
                frame["tools"] == json!([]) && frame["mcp_servers"] == json!([]),
                "sandbox_unavailable"
            );
        }
        let id = frame["session_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .context("Missing session")?;
        self.session = Some(id.to_owned());
        self.initialized = true;
        Ok(())
    }

    fn stream_event(
        &mut self,
        event: &Value,
        emit: &mut impl FnMut(String) -> Result<()>,
    ) -> Result<()> {
        match event["type"].as_str() {
            Some("content_block_start") => ensure!(
                matches!(
                    event["content_block"]["type"].as_str(),
                    Some("text" | "thinking" | "redacted_thinking")
                ),
                "Unexpected Claude tool"
            ),
            Some("content_block_delta") => match event["delta"]["type"].as_str() {
                Some("text_delta") => self.append(
                    event["delta"]["text"].as_str().context("Missing delta")?,
                    emit,
                )?,
                Some("thinking_delta" | "signature_delta") => {}
                _ => bail!("Unexpected Claude content"),
            },
            Some("message_start" | "message_delta" | "message_stop" | "content_block_stop") => {}
            _ => bail!("Unexpected Claude stream"),
        }
        Ok(())
    }

    fn append(&mut self, text: &str, emit: &mut impl FnMut(String) -> Result<()>) -> Result<()> {
        if !text.is_empty() {
            self.bytes += text.len();
            ensure!(self.bytes <= MAX_TEXT_BYTES, "Claude output too large");
            self.text.push_str(text);
            emit(text.to_owned())?;
        }
        Ok(())
    }

    // The assistant message and result may repeat earlier deltas. Only
    // append a suffix when the entire previously emitted prefix matches.
    fn confirm(&mut self, full: &str, emit: &mut impl FnMut(String) -> Result<()>) -> Result<()> {
        let suffix = full
            .strip_prefix(&self.text)
            .context("Inconsistent Claude output")?;
        self.append(suffix, emit)
    }
}

fn assistant_text(frame: &Value) -> Result<String> {
    let mut full = String::new();
    for block in frame["message"]["content"]
        .as_array()
        .context("Invalid Claude message")?
    {
        match block["type"].as_str() {
            Some("text") => full.push_str(block["text"].as_str().context("Missing text")?),
            Some("thinking" | "redacted_thinking") => {}
            _ => bail!("Unexpected Claude tool"),
        }
    }
    Ok(full)
}

// RateLimitInfo status changes are advisory. Only a terminal rate error
// uses the latest hint. A warning or a recovered limit clears it.
// https://github.com/anthropics/claude-agent-sdk-python/blob/64aa88570b29fd37cb3865a554aab3459d83d8d1/src/claude_agent_sdk/types.py#L2045-L2089
fn rejected_usage_window(info: &Value) -> bool {
    info["status"] == "rejected"
        && matches!(
            info["rateLimitType"].as_str(),
            Some("five_hour" | "seven_day" | "seven_day_opus" | "seven_day_sonnet" | "overage")
        )
}
