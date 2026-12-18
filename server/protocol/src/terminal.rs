//! Native host terminals. A terminal grant allows commands with the host
//! user's permissions. A project selects a directory, it is not a sandbox.
use super::{Deserialize, JsonSchema, Serialize};

fn columns() -> u16 {
    80
}
fn rows() -> u16 {
    24
}

model!(OpenTerminal {
    request_id: String,
    /// Required trusted local project. Never accepts a raw filesystem path.
    project_id: String,
    /// Start in this thread's existing local checkout when supplied.
    thread_id: Option<String>,
    #[serde(default = "columns")]
    #[schemars(range(min=1,max=1000))]
    columns: u16,
    #[serde(default = "rows")]
    #[schemars(range(min=1,max=1000))]
    rows: u16
});
model!(ListTerminals {
    project_id: Option<String>
});
model!(ReadTerminal {
    terminal_id: String,
    /// Absolute byte position to start reading. Defaults to zero.
    #[serde(default)]
    cursor: u64,
    /// Up to 65536 bytes at a time.
    #[schemars(range(min=1,max=65536))]
    limit: Option<u32>
});
model!(TerminalInput {
    request_id: String,
    terminal_id: String,
    /// Standard padded base64, 1 through 16384 decoded bytes.
    #[schemars(length(min = 4, max = 21848))]
    data_base64: String
});
model!(ResizeTerminal {
    request_id: String,
    terminal_id: String,
    #[schemars(range(min = 1, max = 1000))]
    columns: u16,
    #[schemars(range(min = 1, max = 1000))]
    rows: u16
});
model!(CloseTerminal {
    request_id: String,
    terminal_id: String
});
model!(Terminal {
    terminal_id: String,
    project_id: String,
    thread_id: Option<String>,
    columns: u16,
    rows: u16,
    running: bool,
    exit_code: Option<i32>,
    exit_signal: Option<i32>,
    /// First byte still retained. Only the latest 256 KiB stay in memory.
    first_cursor: u64,
    /// Total number of bytes emitted by this PTY.
    cursor: u64
});
model!(Terminals {
    terminals: Vec<Terminal>
});
model!(TerminalOutput {
    terminal: Terminal,
    /// Actual start, advanced to firstCursor if data expired.
    start_cursor: u64,
    /// Pass this to terminal.read to continue.
    next_cursor: u64,
    /// True when some requested bytes have already expired.
    truncated: bool,
    /// Raw PTY bytes including escape sequences. Standard padded base64.
    data_base64: String
});
