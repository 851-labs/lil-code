//! Local MCP registrations. Only selected tool descriptions are published
//! to clients with the project's mcp grant. Programs never receive tokens.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Filesystem access requested by a local MCP program.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(description = "")]
pub enum McpAccess {
    /// Only the arguments and an empty temporary directory.
    Isolated,
    /// Also grant read access to the entire trusted project, including ignored files.
    ProjectRead,
}

/// Inspect a local MCP program and list the tools it advertises.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpDiscover {
    pub project_id: String,
    /// Absolute path to a reviewed, self-contained executable. No shell or arguments.
    pub executable: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub access: McpAccess,
}

/// A versioned tool descriptor for review and invocation.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpTool {
    /// Fingerprint of the entire descriptor, including additional metadata.
    pub version: String,
    pub name: String,
    pub description: Option<String>,
    pub input_schema: BTreeMap<String, Value>,
    pub annotations: Option<BTreeMap<String, Value>>,
}

/// Digest of an inspected MCP program and its tool descriptors.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpCatalog {
    pub program_digest: String,
    pub tools: Vec<McpTool>,
}

/// Register an inspected program and the tools approved for a project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpRegister {
    pub request_id: String,
    pub project_id: String,
    pub name: String,
    pub executable: String,
    #[serde(deserialize_with = "crate::input::name")]
    pub access: McpAccess,
    /// Digest returned by mcp.discover.
    pub program_digest: String,
    /// Only the exact reviewed subset of the discovered descriptors.
    #[serde(deserialize_with = "crate::input::objects")]
    pub tools: Vec<McpTool>,
}

/// A project's registered MCP program and approved tools.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpServer {
    pub server_id: String,
    pub name: String,
    pub access: McpAccess,
    pub tools: Vec<McpTool>,
}

/// Select the MCP registrations for a project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpList {
    pub project_id: String,
}

/// MCP registrations visible in the selected project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpServers {
    pub servers: Vec<McpServer>,
}

/// Withdraw access to one tool or a whole registered program.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpRevoke {
    pub request_id: String,
    pub project_id: String,
    pub server_id: String,
    /// Omit to remove the entire registration.
    pub tool: Option<String>,
}

/// Invoke an approved MCP tool with structured arguments.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpCall {
    pub project_id: String,
    pub server_id: String,
    pub tool: String,
    pub arguments: BTreeMap<String, Value>,
}

/// Text, structured data and error status returned by an MCP tool.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct McpResult {
    pub text: Vec<String>,
    pub structured_content: Option<BTreeMap<String, Value>>,
    pub is_error: bool,
}
