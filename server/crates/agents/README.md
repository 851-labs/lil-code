# lil-code-agents

Runs sandboxed [Codex](src/codex.rs), [Claude Code](src/claude.rs) and [ACP](src/acp.rs) clients. OpenCode, Gemini CLI and Antigravity share the ACP transport. Each turn gets its own output, tools and approval decisions.

The [runtime](../runtime/) selects the account and saves the conversation. [Session admission](src/sessions.rs) checks which workers can be reused. [Shared workers](src/sessions/shared.rs) route compatible Codex chats and folderless OpenCode chats independently.

[Source](src/lib.rs) · [Tests](tests/)
