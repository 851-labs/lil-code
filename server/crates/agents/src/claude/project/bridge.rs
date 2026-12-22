//! Claude Code's SDK MCP transport uses control messages on the existing
//! stdio pipes. No MCP executable, local socket or bearer is given to the CLI.
//! See anthropics/claude-agent-sdk-python a1ee244, _internal/query.py.
use super::{Tools, field};
use crate::{Interrupted, ProjectTool, project::definitions};
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashSet;

const INITIALIZE: &str = "lil-init";
const SERVER: &str = "lilcode";

pub(super) fn initialize() -> Value {
    json!({"type":"control_request","request_id":INITIALIZE,"request":{"subtype":"initialize"}})
}

#[derive(Default, Eq, PartialEq)]
enum Phase {
    #[default]
    Start,
    Negotiated,
    Initialized,
    Listed,
}

#[derive(Default)]
pub(super) struct Bridge {
    phase: Phase,
    confirmed: bool,
    requests: HashSet<String>,
    messages: HashSet<Value>,
    uses: HashSet<String>,
}

pub(super) struct Address {
    request: String,
    message: Option<Value>,
}

impl Address {
    pub(super) fn reply(self, body: Value) -> Value {
        let mut response = json!({"jsonrpc":"2.0","result":body});
        if let Some(id) = self.message {
            response["id"] = id;
        }
        json!({
            "type":"control_response",
            "response":{"subtype":"success","request_id":self.request,
                        "response":{"mcp_response":response}}
        })
    }
}

pub(super) struct Request {
    pub(super) address: Address,
    pub(super) id: String,
    pub(super) operation: ProjectTool,
}

pub(super) enum Next {
    Confirmed,
    Reply(Value),
    Invoke(Request),
}

impl Bridge {
    // Leave room for another full turn (up to 128 tool calls). Never clear
    // replay protection while the same provider pipe is alive.
    pub(super) fn reusable(&self) -> bool {
        self.requests.len() < 128
    }

    pub(super) fn ready(&self) -> bool {
        self.confirmed && self.phase == Phase::Listed
    }

    pub(super) fn receive(&mut self, tools: &mut Tools, frame: &Value) -> Result<Next> {
        ensure!(
            frame["parent_tool_use_id"].is_null() && frame["agent_id"].is_null(),
            "Unexpected Claude session"
        );
        match field(&frame["type"])? {
            "control_response" => {
                let response = &frame["response"];
                ensure!(
                    !self.confirmed
                        && response["request_id"] == INITIALIZE
                        && response["subtype"] == "success"
                        && response["response"]["current_permission_mode"] == "dontAsk",
                    "sandbox_unavailable"
                );
                self.confirmed = true;
                return Ok(Next::Confirmed);
            }
            "control_cancel_request" => return Err(Interrupted.into()),
            "control_request" => {}
            _ => bail!("Unexpected Claude control frame"),
        }

        let request = field(&frame["request_id"])?;
        let body = &frame["request"];
        let message = &body["message"];
        ensure!(
            body["subtype"] == "mcp_message"
                && body["server_name"] == SERVER
                && message["jsonrpc"] == "2.0"
                && message.get("result").is_none()
                && message.get("error").is_none()
                && self.requests.len() < 256
                && self.requests.insert(request.into()),
            "Unexpected Claude callback"
        );
        let method = field(&message["method"])?;
        if method == "notifications/cancelled" {
            return Err(Interrupted.into());
        }
        let id = message.get("id");
        if method == "notifications/initialized" {
            ensure!(id.is_none(), "Invalid MCP notification");
        } else {
            ensure!(
                id.is_some_and(
                    |v| (v.is_i64() || field(v).is_ok()) && self.messages.insert(v.clone())
                ),
                "Invalid MCP request"
            );
        }
        let address = Address {
            request: request.into(),
            message: id.cloned(),
        };
        let params = &message["params"];
        let result = match method {
            "initialize" if self.phase == Phase::Start => {
                let version = field(&params["protocolVersion"])?;
                ensure!(
                    matches!(version, "2025-11-25" | "2025-06-18" | "2025-03-26"),
                    "sandbox_unavailable"
                );
                self.phase = Phase::Negotiated;
                json!({"protocolVersion":version,"capabilities":{"tools":{}},
                       "serverInfo":{"name":SERVER,"version":env!("CARGO_PKG_VERSION")}})
            }
            "notifications/initialized" if self.phase == Phase::Negotiated => {
                self.phase = Phase::Initialized;
                json!({})
            }
            "tools/list" if matches!(self.phase, Phase::Initialized | Phase::Listed) => {
                self.phase = Phase::Listed;
                json!({"tools":definitions(tools.calls.access())})
            }
            "ping" if self.phase != Phase::Start => json!({}),
            "tools/call" if self.ready() => {
                // MCP's JSON-RPC ID and the CLI's control request ID are
                // transport IDs. Only the tool use ID identifies the item.
                let id = field(&params["_meta"]["claudecode/toolUseId"])?;
                ensure!(!self.uses.contains(id), "Repeated Claude tool use");
                let operation =
                    tools
                        .calls
                        .take(id, field(&params["name"])?, &params["arguments"])?;
                self.uses.insert(id.into());
                return Ok(Next::Invoke(Request {
                    address,
                    id: id.into(),
                    operation,
                }));
            }
            _ => bail!("Unexpected MCP request"),
        };
        Ok(Next::Reply(address.reply(result)))
    }
}
