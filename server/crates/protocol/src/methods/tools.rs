//! MCP, extensions and interactive terminals.

use super::{
    Method,
    Permission::{Owner, Scoped},
};
use crate::{
    Ack, CloseTerminal, ExtensionContent, ExtensionEnable, ExtensionInspect, ExtensionList,
    ExtensionRevoke, Extensions, ListTerminals, McpCall, McpCatalog, McpDiscover, McpList,
    McpRegister, McpResult, McpRevoke, McpServer, McpServers, OpenTerminal, ReadTerminal,
    ResizeTerminal, Scope, Terminal, TerminalInput, TerminalOutput, Terminals,
};
use serde_json::json;

pub const EXTENSION_ENABLE: Method<ExtensionEnable, Ack> = Method::mutation(
    "extension.enable",
    Owner,
    "Expose a reviewed local extension version to this project's clients",
    || {
        json!({
            "requestId": "e1",
            "projectId": "p1",
            "path": ".agents/skills/review/SKILL.md",
            "digest": "reviewed-digest"
        })
    },
);

pub const EXTENSION_INSPECT: Method<ExtensionInspect, ExtensionContent> = Method::query(
    "extension.inspect",
    Scoped(Scope::Extension),
    "Read a skill or inspect plugin requirements without executing code",
    || json!({"projectId": "p1", "path": ".agents/skills/review/SKILL.md"}),
);

pub const EXTENSION_LIST: Method<ExtensionList, Extensions> = Method::query(
    "extension.list",
    Scoped(Scope::Extension),
    "List skills and plugin metadata in a trusted project",
    || json!({"projectId": "p1"}),
);

pub const EXTENSION_REVOKE: Method<ExtensionRevoke, Ack> = Method::mutation(
    "extension.revoke",
    Owner,
    "Withdraw project access to one local extension",
    || {
        json!({
            "requestId": "e2",
            "projectId": "p1",
            "path": ".agents/skills/review/SKILL.md"
        })
    },
);

pub const MCP_CALL: Method<McpCall, McpResult> = Method::query(
    "mcp.call",
    Scoped(Scope::Mcp),
    "Run an approved read-only MCP tool in a fresh sandbox",
    || {
        json!({
            "projectId": "p1",
            "serverId": "s1",
            "tool": "headings",
            "arguments": {}
        })
    },
);

pub const MCP_DISCOVER: Method<McpDiscover, McpCatalog> = Method::query(
    "mcp.discover",
    Owner,
    "Run a reviewed local MCP program in a temporary sandbox and inspect its tools",
    || {
        json!({
            "projectId": "p1",
            "executable": "/opt/tools/outline",
            "access": "isolated"
        })
    },
);

pub const MCP_LIST: Method<McpList, McpServers> = Method::query(
    "mcp.list",
    Scoped(Scope::Mcp),
    "List locally approved tools in a trusted project",
    || json!({"projectId": "p1"}),
);

pub const MCP_REGISTER: Method<McpRegister, McpServer> = Method::mutation(
    "mcp.register",
    Owner,
    "Pin a local MCP program and approve selected tools",
    || {
        json!({
            "requestId": "m1",
            "projectId": "p1",
            "name": "outline",
            "executable": "/opt/tools/outline",
            "access": "isolated",
            "programDigest": "digest",
            "tools": [{"name": "headings", "version": "revision", "inputSchema": {"type": "object"}}]
        })
    },
);

pub const MCP_REVOKE: Method<McpRevoke, Ack> = Method::mutation(
    "mcp.revoke",
    Owner,
    "Remove a local MCP registration or one approved tool",
    || json!({"requestId": "m2", "projectId": "p1", "serverId": "s1"}),
);

pub const TERMINAL_CLOSE: Method<CloseTerminal, Ack> = Method::mutation(
    "terminal.close",
    Scoped(Scope::Terminal),
    "Terminate this shell group and forget its replay buffer",
    || json!({"requestId": "close-1", "terminalId": "s1"}),
);

pub const TERMINAL_INPUT: Method<TerminalInput, Ack> = Method::mutation(
    "terminal.input",
    Scoped(Scope::Terminal),
    "Queue raw PTY input encoded as standard base64",
    || json!({"requestId": "input-1", "terminalId": "s1", "dataBase64": "cHdkCg=="}),
);

pub const TERMINAL_LIST: Method<ListTerminals, Terminals> = Method::query(
    "terminal.list",
    Scoped(Scope::Terminal),
    "List accessible local shells and their exit status",
    || json!({}),
);

pub const TERMINAL_OPEN: Method<OpenTerminal, Terminal> = Method::mutation(
    "terminal.open",
    Scoped(Scope::Terminal),
    "Open a native shell with this host user's full permissions",
    || json!({"requestId": "shell-1", "projectId": "p1", "columns": 80, "rows": 24}),
);

pub const TERMINAL_READ: Method<ReadTerminal, TerminalOutput> = Method::query(
    "terminal.read",
    Scoped(Scope::Terminal),
    "Read raw PTY bytes from an absolute byte cursor",
    || json!({"terminalId": "s1", "cursor": 0}),
);

pub const TERMINAL_RESIZE: Method<ResizeTerminal, Ack> = Method::mutation(
    "terminal.resize",
    Scoped(Scope::Terminal),
    "Resize the PTY in columns and rows",
    || json!({"requestId": "size-1", "terminalId": "s1", "columns": 120, "rows": 40}),
);
