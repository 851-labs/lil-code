//! Native host terminals. A terminal grant allows commands with the host
//! user's permissions. A project selects a directory, it is not a sandbox.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn columns() -> u16 {
    80
}
fn rows() -> u16 {
    24
}

/// Start a host shell in a project or thread checkout.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct OpenTerminal {
    pub request_id: String,
    /// Required trusted local project. Never accepts a raw filesystem path.
    pub project_id: String,
    /// Start in this thread's existing local checkout when supplied.
    pub thread_id: Option<String>,
    #[serde(default = "columns")]
    #[schemars(range(min = 1, max = 1000))]
    pub columns: u16,
    #[serde(default = "rows")]
    #[schemars(range(min = 1, max = 1000))]
    pub rows: u16,
}

/// Select host terminals, optionally limited to one project.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ListTerminals {
    pub project_id: Option<String>,
}

/// Request output starting at a terminal byte cursor.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ReadTerminal {
    pub terminal_id: String,
    /// Absolute byte position to start reading. Defaults to zero.
    #[serde(default)]
    pub cursor: u64,
    /// Up to 65536 bytes at a time.
    #[schemars(range(min = 1, max = 65536))]
    pub limit: Option<u32>,
}

/// Write encoded bytes to a host terminal.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TerminalInput {
    pub request_id: String,
    pub terminal_id: String,
    /// Standard padded base64, 1 through 16384 decoded bytes.
    #[schemars(length(min = 4, max = 21848))]
    pub data_base64: String,
}

/// Set the dimensions of a terminal in character cells.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct ResizeTerminal {
    pub request_id: String,
    pub terminal_id: String,
    #[schemars(range(min = 1, max = 1000))]
    pub columns: u16,
    #[schemars(range(min = 1, max = 1000))]
    pub rows: u16,
}

/// Close a host terminal by ID.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct CloseTerminal {
    pub request_id: String,
    pub terminal_id: String,
}

/// Identity, dimensions, process state and retained cursor range of a terminal.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Terminal {
    pub terminal_id: String,
    pub project_id: String,
    pub thread_id: Option<String>,
    pub columns: u16,
    pub rows: u16,
    pub running: bool,
    pub exit_code: Option<i32>,
    pub exit_signal: Option<i32>,
    /// First byte still retained. Only the latest 256 KiB stay in memory.
    pub first_cursor: u64,
    /// Total number of bytes emitted by this PTY.
    pub cursor: u64,
}

/// Terminals visible to the requesting client.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct Terminals {
    pub terminals: Vec<Terminal>,
}

/// A bounded range of terminal output and its continuation cursor.
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[schemars(description = "")]
pub struct TerminalOutput {
    pub terminal: Terminal,
    /// Actual start, advanced to firstCursor if data expired.
    pub start_cursor: u64,
    /// Pass this to terminal.read to continue.
    pub next_cursor: u64,
    /// True when some requested bytes have already expired.
    pub truncated: bool,
    /// Raw PTY bytes including escape sequences. Standard padded base64.
    pub data_base64: String,
}
