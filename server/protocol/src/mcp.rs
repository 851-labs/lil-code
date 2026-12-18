//! Local MCP registrations. Only selected tool descriptions are published
//! to clients with the project's mcp grant. Programs never receive tokens.
use super::{Deserialize, JsonSchema, Serialize, Value};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum McpAccess {
    /// Only the arguments and an empty temporary directory.
    Isolated,
    /// Also grant read access to the entire trusted project, including ignored files.
    ProjectRead,
}

model!(McpDiscover {
    project_id: String,
    /// Absolute path to a reviewed, self-contained executable. No shell or arguments.
    executable: String,
    access: McpAccess,
});
model!(McpTool{
    /// Fingerprint of the entire descriptor, including additional metadata.
    version: String,
    name: String,
    description: Option<String>,
    input_schema: BTreeMap<String,Value>,
    annotations: Option<BTreeMap<String,Value>>,
});
model!(McpCatalog{
    program_digest: String,
    tools: Vec<McpTool>,
});
model!(McpRegister{
    request_id: String,
    project_id: String,
    name: String,
    executable: String,
    access: McpAccess,
    /// Digest returned by mcp.discover.
    program_digest: String,
    /// Only the exact reviewed subset of the discovered descriptors.
    tools: Vec<McpTool>,
});
model!(McpServer {
    server_id: String,
    name: String,
    access: McpAccess,
    tools: Vec<McpTool>,
});
model!(McpList { project_id: String });
model!(McpServers {servers: Vec<McpServer>});
model!(McpRevoke {
    request_id: String,
    project_id: String,
    server_id: String,
    /// Omit to remove the entire registration.
    tool: Option<String>,
});
model!(McpCall {
    project_id: String,
    server_id: String,
    tool: String,
    arguments: BTreeMap<String, Value>,
});
model!(McpResult {
    text: Vec<String>,
    structured_content: Option<BTreeMap<String, Value>>,
    is_error: bool,
});
