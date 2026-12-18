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

const MAX_FRAME_BYTES: u64 = 2 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

pub(super) async fn exchange(
    child: &mut Child,
    prompt: &str,
    mut emit: impl FnMut(String) -> Result<()>,
) -> Result<()> {
    let input = json!({
        "type": "user",
        "session_id": "",
        "parent_tool_use_id": null,
        "message": {"role": "user", "content": prompt}
    });
    let mut line = serde_json::to_vec(&input)?;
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
        ensure!(data.last() == Some(&b'\n'), "Invalid Claude response");
        let frame = serde_json::from_slice(&data)?;
        if reply.handle(&frame, &mut emit)? {
            break;
        }
    }
    let exit = timeout(Duration::from_secs(10), child.wait()).await??;
    ensure!(exit.success(), "Claude failed after result");
    Ok(())
}

#[derive(Default)]
pub(super) struct Reply {
    session: Option<String>,
    text: String,
}

impl Reply {
    pub(super) fn handle(
        &mut self,
        frame: &Value,
        emit: &mut impl FnMut(String) -> Result<()>,
    ) -> Result<bool> {
        let kind = frame["type"].as_str().context("Missing Claude event")?;
        if matches!(
            frame["error"].as_str(),
            Some("authentication_failed" | "authentication_error" | "invalid_api_key")
        ) {
            bail!("reauth_required")
        }
        if kind == "system" && frame["subtype"] == "init" {
            self.initialize(frame)?;
            return Ok(false);
        }
        if kind == "rate_limit_event"
            || (kind == "system" && frame["subtype"] != "permission_denied")
        {
            return Ok(false);
        }
        ensure!(
            self.session.is_some()
                && frame["session_id"].as_str() == self.session.as_deref()
                && frame["parent_tool_use_id"].is_null(),
            "Unexpected Claude session"
        );
        match kind {
            "stream_event" => self.stream_event(&frame["event"], emit)?,
            "assistant" => self.confirm(&assistant_text(frame)?, emit)?,
            "result" => {
                self.confirm(result_text(frame)?, emit)?;
                return Ok(true);
            }
            _ => bail!("Unexpected Claude event"),
        }
        Ok(false)
    }

    fn initialize(&mut self, frame: &Value) -> Result<()> {
        ensure!(
            self.session.is_none()
                && frame["tools"] == json!([])
                && frame["mcp_servers"] == json!([])
                && frame["permissionMode"] == "dontAsk",
            "sandbox_unavailable"
        );
        let id = frame["session_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .context("Missing session")?;
        self.session = Some(id.to_owned());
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
            ensure!(
                self.text.len() + text.len() <= MAX_TEXT_BYTES,
                "Claude output too large"
            );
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
    ensure!(frame["error"].is_null(), "Claude request failed");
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

fn result_text(frame: &Value) -> Result<&str> {
    ensure!(
        frame["subtype"] == "success"
            && frame["is_error"] == false
            && matches!(
                frame["stop_reason"].as_str(),
                Some("end_turn" | "stop_sequence") | None
            )
            && (frame["permission_denials"].is_null() || frame["permission_denials"] == json!([])),
        "Incomplete Claude result"
    );
    frame["result"]
        .as_str()
        .filter(|s| !s.is_empty())
        .context("Empty Claude result")
}
