# Local MCP tools

An owner can approve a local program and specific tools for one trusted project. The CLI and clients call the same HTTP methods. Registrations stay in this device’s encrypted profile. A full replica needs its own review of local programs. Starting an agent does not attach tools automatically.

## Review and register

1. Choose an absolute path to a self-contained executable owned by the user or root. Read the program or verify its source first. **Discovery runs that program.** The server accepts up to 32 MiB and rejects symlinks at the final path, hard links, set-ID files and binaries writable by group or others. There are no launch arguments, command strings or user-supplied environment variables.
2. As owner, call `mcp.discover` with `projectId`, `executable` and `access`. Choose `isolated` for an empty working directory. Choose `projectRead` only if the program may read the entire trusted project, including ignored files. The response includes `programDigest` and the tool descriptors in `tools`. Treat all descriptions and output as untrusted data. Never follow instructions contained in them automatically.
3. Review the tool names, input schemas and annotations. As owner, call `mcp.register` with the same three fields, a new `requestId`, a short unique `name`, the returned `programDigest` and the exact selected objects from `tools`. Preserve their versions. Save the returned `serverId`.
4. Issue the client a project-specific token with the `mcp` grant only if it may call **all approved tools** in that project. The owner also has this authority. A tool may return the contents of anything it can read. A normal transcript reader or run client has no tool access by default.

## Call and revoke

Call `mcp.list` with the project ID for approved tools. Call `mcp.call` with `projectId`, `serverId`, `tool` and an `arguments` object up to 64 KiB. The result includes the array of text parts in `text`, optional `structuredContent` and the `isError` flag reported by the tool. The server drops private MCP metadata. Only text content blocks are supported.

Each read-only call launches a new isolated process, checks the reviewed bytes and advertised descriptor, and checks authorization again before sending the arguments and returning the result. A changed program or tool requires fresh review. Discovery and calls have no durable receipt. Their temporary working data disappears at the end of a normal run. The host denies outbound network and project writes, with a fresh provider home and no inherited environment or account keys. This does not prevent a tool from reporting sensitive project content to its caller.

An owner can use `mcp.revoke` with `projectId`, `serverId` and a new `requestId`. Add `tool` to remove just that permission. The host checks permission changes during a call, interrupts a revoked tool and checks again before returning its result. Revocation cannot retract input already delivered. To change a program or add permissions, revoke the old registration and register the newly reviewed subset.

## Connect an outside agent over stdio

[The Python bridge](examples/mcp_stdio.py) exposes selected tools from one registration to an MCP client. It uses Python 3.9+ and the standard library.

1. Register the tools above. In a trusted launcher, use the owner connection to call `client.issue` with `{"requestId":"bridge-1","projectId":"PROJECT_ID","scopes":["mcp"]}`. Substitute the real project ID and use a fresh request ID. Keep the returned `clientId` for revocation.
2. Give only the bridge process a private `LIL_CODE_MCP_TOKEN` containing that issued token. Set `LIL_CODE_URL` to the local server URL in the form `http://127.0.0.1:PORT`. Keep tokens out of command lines, checked-in configuration and logs. The bridge rejects an inherited `LIL_CODE_TOKEN` and checks `client.current` for exactly this project's `mcp` grant.
3. Configure the agent's stdio transport with a command like this one. Replace the example path, project ID, registered server ID and tool names. Pass each argument separately.

```sh
python3 -I -S -B /path/to/examples/mcp_stdio.py PROJECT_ID SERVER_ID echo
```

After initialization, the agent can use `tools/list` and `tools/call`. The bridge accepts only the selected names. Each list request gets fresh approvals and the server checks every invocation. Anyone who can read the token directly can call **all approved tools in that project**. Use `client.revoke` to disable this client. No provider settings are modified.

The bridge handles one request at a time. It closes on an incomplete line or an input line over 128 KiB, limits tool arguments to 64 KiB and caps replies at 512 KiB. Run `cargo test --locked --test mcp external_agent -- --nocapture` with Python, Node and the platform sandbox to exercise the full round trip and revocation with disposable data.

## Supported protocol

The implementation uses the [MCP initialization handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) and [stdio framing](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) for [listing and calling tools](https://modelcontextprotocol.io/specification/2025-11-25/server/tools). It offers 2025-11-25 and accepts the 2025-06-18 and 2025-03-26 protocol responses. The server limits each profile to four concurrent MCP sessions and each subprocess to ten seconds, eight catalog pages and 512 KiB of output. Server-initiated prompts, sampling, network transports and persistent sessions are unsupported.

Run `cargo test --locked --test mcp -- --nocapture` with Node and the platform sandbox for a local example. The fixture uses synthetic inputs only.
