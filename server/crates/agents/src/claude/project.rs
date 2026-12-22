//! The SDK channel is the only route from Claude's empty sandbox to host
//! tools. Never offer the built-in shell, file tools, plugins or subagents.
mod bridge;
#[cfg(test)]
mod tests;

use super::stream::{Reply, request};
use crate::{
    Event, Interrupted, Peer,
    project::{Active, Calls, definitions},
};
use anyhow::{Context, Result, bail, ensure};
use bridge::{Address, Bridge, Next, Request};
use lil_code_protocol::{Access, ToolOutcome};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    time::Duration,
};
use tokio::{process::Command, time::timeout};

const PREFIX: &str = "mcp__lilcode__";
const SETUP_TIMEOUT: Duration = Duration::from_secs(25);

fn names(access: Access) -> Vec<String> {
    let mut names: Vec<_> = definitions(access)
        .iter()
        .filter_map(|t| t["name"].as_str().map(|s| format!("{PREFIX}{s}")))
        .collect();
    names.sort_unstable();
    names
}

pub(super) fn configure(cmd: &mut Command, access: Access) {
    let config = json!({"mcpServers":{"lilcode":{"type":"sdk","name":"lilcode"}}});
    cmd.arg("--allowedTools")
        .args(names(access))
        .arg("--mcp-config")
        .arg(config.to_string());
}

fn field(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256)
        .context("Invalid Claude project field")
}

fn name(block: &Value) -> Result<&str> {
    field(&block["name"])?
        .strip_prefix(PREFIX)
        .context("Unexpected Claude tool")
}

pub(super) struct Tools {
    calls: Calls,
    echoes: HashSet<String>,
    partial: Option<(String, String, String)>,
}

impl Tools {
    fn new(access: Access) -> Self {
        Self {
            calls: Calls::new(access),
            echoes: HashSet::new(),
            partial: None,
        }
    }

    pub(super) fn initialize(&self, frame: &Value) -> Result<()> {
        let mut actual: Vec<String> = serde_json::from_value(frame["tools"].clone())?;
        actual.sort_unstable();
        let servers = frame["mcp_servers"]
            .as_array()
            .context("Missing Claude tool servers")?;
        ensure!(
            actual == names(self.calls.access())
                && servers.len() == 1
                && servers[0]["name"] == "lilcode"
                && servers[0]["source"] == "sdk"
                && servers[0]["status"] == "connected",
            "sandbox_unavailable"
        );
        Ok(())
    }

    // Only a complete assistant tool block announces an operation. The
    // subsequent callback must match its name, arguments and tool use ID.
    pub(super) fn observe(&mut self, frame: &Value) -> Result<bool> {
        match field(&frame["type"])? {
            "stream_event" => {
                let event = &frame["event"];
                let block = &event["content_block"];
                if event["type"] == "content_block_start" && block["type"] == "tool_use" {
                    ensure!(self.partial.is_none(), "Overlapping Claude blocks");
                    self.partial = Some((
                        field(&block["id"])?.into(),
                        name(block)?.into(),
                        String::new(),
                    ));
                    return Ok(true);
                }
                if event["type"] == "content_block_delta"
                    && event["delta"]["type"] == "input_json_delta"
                {
                    let (_, _, partial) =
                        self.partial.as_mut().context("Missing Claude tool block")?;
                    let delta = event["delta"]["partial_json"]
                        .as_str()
                        .context("Missing Claude input")?;
                    ensure!(
                        partial.len() + delta.len() <= 160 * 1024,
                        "Oversized Claude tool block"
                    );
                    partial.push_str(delta);
                    return Ok(true);
                }
            }
            "assistant" if frame["error"].is_null() => {
                let blocks = frame["message"]["content"]
                    .as_array()
                    .context("Missing Claude blocks")?;
                if let [block] = blocks.as_slice()
                    && block["type"] == "tool_use"
                {
                    ensure!(frame["message"]["role"] == "assistant", "Unexpected role");
                    let id = field(&block["id"])?;
                    let tool = name(block)?;
                    if let Some((partial_id, partial_name, input)) = self.partial.take() {
                        ensure!(
                            partial_id == id
                                && partial_name == tool
                                && (input.is_empty()
                                    || serde_json::from_str::<Value>(&input)? == block["input"]),
                            "Changed Claude tool block"
                        );
                    }
                    self.calls.announce(id, tool, &block["input"])?;
                    return Ok(true);
                }
            }
            "user" => {
                // Echoed content is untrusted. Persist only the host's result.
                let blocks = frame["message"]["content"]
                    .as_array()
                    .context("Missing tool results")?;
                ensure!(
                    frame["message"]["role"] == "user" && !blocks.is_empty(),
                    "Unexpected role"
                );
                for block in blocks {
                    ensure!(
                        block["type"] == "tool_result"
                            && self.echoes.remove(field(&block["tool_use_id"])?),
                        "Unexpected Claude tool result"
                    );
                }
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    fn finish(self) -> Result<()> {
        ensure!(
            self.echoes.is_empty() && self.partial.is_none(),
            "Incomplete Claude tool"
        );
        self.calls.finish()
    }
}

fn control(
    bridge: &mut Bridge,
    tools: &mut Tools,
    frame: &Value,
    session: Option<&str>,
) -> Result<Next> {
    // SDK MCP callbacks usually have no session field. They still require
    // the matching assistant announcement from this turn on the same pipe.
    if let (Some(expected), Some(id)) = (session, frame.get("session_id")) {
        ensure!(id == expected, "Unexpected Claude session");
    }
    bridge.receive(tools, frame)
}

async fn initialize(
    io: &mut Peer,
    bridge: &mut Bridge,
    tools: &mut Tools,
    session: Option<&str>,
) -> Result<()> {
    io.send(bridge::initialize()).await?;
    while !bridge.ready() {
        match control(bridge, tools, &io.recv().await?, session)? {
            Next::Reply(frame) => io.send(frame).await?,
            Next::Confirmed => {}
            Next::Invoke(_) => bail!("Premature Claude tool"),
        }
    }
    Ok(())
}

// Only the SDK handshake and replay guards span prompts. All permissions,
// pending calls, results and approval futures belong to the current turn.
#[derive(Default)]
pub(super) struct Connection(Bridge);

impl Connection {
    pub(super) fn reusable(&self) -> bool {
        self.0.reusable()
    }

    pub(super) async fn turn(
        &mut self,
        io: &mut Peer,
        prompt: &str,
        session: Option<&str>,
    ) -> Result<()> {
        let bridge = &mut self.0;
        let mut tools = Tools::new(io.access);
        if !bridge.ready() {
            timeout(SETUP_TIMEOUT, initialize(io, bridge, &mut tools, session))
                .await
                .context("timeout")??;
        }
        io.send(request(prompt, session.unwrap_or_default()))
            .await?;

        let mut reply = Reply::new(session);
        let mut queue: VecDeque<Request> = VecDeque::new();
        let mut active: Option<(Address, String, Active)> = None;
        loop {
            if active.is_none()
                && let Some(request) = queue.pop_front()
            {
                let tool = Active::new(io.output.as_mut(), request.operation)?;
                active = Some((request.address, request.id, tool));
            }
            // Keep consuming cancellations and EOF during human approvals.
            // Multiple tool blocks in one message share a single approval slot.
            let frame = if let Some((_, _, tool)) = &mut active {
                tokio::select! {
                    biased;
                    incoming = io.recv() => incoming.map_err(|_| Interrupted)?,
                    result = &mut tool.work => {
                        let result = result?;
                        let (address, id, done) = active.take().context("Missing operation")?;
                        done.finish(io, &result).await?;
                        tools.echoes.insert(id);
                        io.send(address.reply(json!({
                            "content":[{"type":"text","text":result.text}],
                            "isError":result.outcome != ToolOutcome::Completed
                        }))).await?;
                        continue;
                    }
                }
            } else {
                io.recv().await?
            };
            if field(&frame["type"])?.starts_with("control_") {
                match control(bridge, &mut tools, &frame, session)? {
                    Next::Confirmed => bail!("Unexpected Claude confirmation"),
                    Next::Reply(value) => io.send(value).await?,
                    Next::Invoke(request) => {
                        ensure!(queue.len() < 16, "Too many Claude callbacks");
                        queue.push_back(request);
                    }
                }
                continue;
            }
            ensure!(
                frame["type"] != "result" || (active.is_none() && queue.is_empty()),
                Interrupted
            );
            if reply.receive(
                &frame,
                &mut |text| {
                    io.visible = true;
                    io.output.emit(Event::Text(text))
                },
                Some(&mut tools),
            )? {
                return tools.finish();
            }
        }
    }
}
