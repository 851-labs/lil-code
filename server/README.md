# Lil Code server

[Run the server](https://code.lil.tech/server) · [CLI](https://code.lil.tech/cli) · [HTTP protocol](https://code.lil.tech/protocol) · [API reference](https://code.lil.tech/api) · [Build a client](https://code.lil.tech/build-a-client)

The workspace builds one executable, `lil-code`. The CLI, Mac app and third-party clients use the same HTTP API.

| Crate | Responsibility |
| --- | --- |
| [agents](crates/agents/) | Codex, Claude Code, OpenCode and scripted agent adapters |
| [cli](crates/cli/) | Commands, foreground server, terminal attachment and the [Linux service](crates/cli/src/service/) |
| [client](crates/client/) | Typed requests and server-sent events over loopback HTTP |
| [projects](crates/projects/) | File access, protected paths, Git, patches and worktrees |
| [protocol](crates/protocol/) | Wire types, method signatures, permissions and discovery |
| [runtime](crates/runtime/) | Authenticated commands, permissions, turn ownership, scheduling and change notifications |
| [sandbox](crates/sandbox/) | Process and filesystem isolation on macOS and Linux |
| [server](crates/server/) | Profile startup, HTTP requests, error responses and server-sent events |
| [store](crates/store/) | Encrypted local profiles, records, transaction receipts and durable history |
| [sync](crates/sync/) | Pairing invitations, signed membership and replication rules |
| [terminal](crates/terminal/) | Host shells, input, resizing, reconnects and bounded output history |
| [transport](crates/transport/) | Authenticated connections between paired devices |

## Development

Use stable Rust, a C compiler, OpenSSL development headers and Git. Run from `server/`.

```sh
cargo build --locked
cargo run --locked -- --help
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --locked --no-deps
```

To install the executable locally, run `cargo install --locked --path crates/cli` from `server/`.

To change an API method, start with its [protocol definition](crates/protocol/src/methods.rs) and [runtime registration](crates/runtime/src/api/registry.rs). The [dispatcher](crates/runtime/src/api.rs) checks permissions and retries, commits changes, then [starts work](crates/runtime/src/api/effect.rs). Check the docs against the built binary with `target/debug/lil-code api export | node ../site/scripts/import-api.mjs --check`.

## Tests

Each crate owns its tests. Keep checks of private details in a `#[cfg(test)]` module under `src/`. Exercise public behavior in named integration tests under `tests/`, such as [peer connections](crates/transport/tests/peers.rs) and [turns without HTTP](crates/runtime/tests/turns.rs).

The [CLI integration tests](crates/cli/tests/) run the executable with temporary profiles and scripted providers. Install Python 3.9+ and Node.js. Provider tests use `sandbox-exec` on macOS or Bubblewrap with unprivileged user namespaces on Linux. The [MCP bridge test](crates/cli/tests/mcp.rs) exercises the [public download](https://code.lil.tech/examples/mcp_stdio.py) from a full repository checkout.

[System tests](crates/cli/tests/system/) cover terminal attachment, pairing, remote execution and live providers. Run two-host checks from `server/` with the same source revision on both hosts. Set `--peer-dir` to the peer’s absolute `server/` path. Live inference requires `--allow-inference` and can incur charges.

Run the [Linux service test](crates/cli/tests/system/linux_service.py) only in a disposable VM with systemd and Python 3.11+. It installs, upgrades and removes the background service for the current user.
