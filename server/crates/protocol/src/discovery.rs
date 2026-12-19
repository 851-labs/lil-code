//! Protocol negotiation, method schemas and configured agents.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Major version of the local HTTP API. Paired devices negotiate separately.
pub const HTTP_VERSION: u8 = 1;

/// Protocol version, host identity and capabilities of the running server.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Hello {
    pub version: u8,
    pub device_id: String,
    pub capabilities: Vec<String>,
    pub max_request_bytes: usize,
}

/// Discovery metadata for a single API method.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Info {
    pub name: String,
    pub summary: String,
    pub grant: String,
    pub mutation: bool,
}

/// The methods advertised by `api.list`.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Catalog {
    pub methods: Vec<Info>,
}

/// Input and result schemas plus an example request for one method.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Description {
    pub method: Info,
    pub input_schema: Value,
    pub result_schema: Value,
    pub example: Value,
}

/// Select a method by its full name for `api.describe`.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Describe {
    pub method: String,
}

/// Local configuration and account requirements for one agent.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Agent {
    pub agent: String,
    pub available: bool,
    pub requires_account: bool,
}

/// The agents reported by `agent.list` without checking sign-in.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Agents {
    pub agents: Vec<Agent>,
}
