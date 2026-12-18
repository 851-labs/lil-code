# Lil Code server

The [server guide](https://code.lil.tech/server) covers installation and first use. See the [CLI](https://code.lil.tech/cli), [account sign-ins](https://code.lil.tech/accounts), [Linux service](https://code.lil.tech/linux), [MCP tools](https://code.lil.tech/mcp) and [extensions](https://code.lil.tech/extensions) for setup and permissions.

## Build and test

Use stable Rust, a C compiler, OpenSSL development headers and Git. Run these commands from `server/`.

```sh
cargo build --locked
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --locked --no-deps
```

The tests use temporary profiles, disposable repositories and scripted providers. Install Python 3.9+ and Node.js for the external clients. Provider tests use `sandbox-exec` on macOS and Bubblewrap with unprivileged user namespaces on Linux. Use `--nocapture` to see skipped checks when a tool is missing.

## Where to start

| Area | Responsibility |
| --- | --- |
| [CLI](src/main.rs) | Foreground startup, terminal, pairing and per-user Linux service |
| [Rust client](crates/client/src/lib.rs) | Typed commands and server-sent events over loopback HTTP |
| [Protocol](crates/protocol/src/lib.rs) | Wire types and [typed method definitions](crates/protocol/src/methods.rs) |
| [Server](crates/server/src/lib.rs) | HTTP, permissions, local execution and durable state |
| [Sandbox](crates/sandbox/src/lib.rs) | Filesystem and process isolation for tools |
| [Transport](crates/transport/src/lib.rs) | Direct authenticated device connections |

## Follow a turn through the server

1. [HTTP](crates/server/src/api/http.rs) extracts the bearer token. The [dispatcher](crates/server/src/api.rs) authenticates the caller, checks permissions and looks for a [previous result](crates/server/src/api/retries.rs).
2. [Turn admission](crates/server/src/threads/start.rs) checks the [local directory](crates/server/src/threads/location.rs) and [account](crates/server/src/threads/authorize.rs). It records the turn and defers the worker launch.
3. The dispatcher commits the turn and [receipt](crates/server/src/db/receipts.rs) together. Only then does it [launch the worker](crates/server/src/api/effect.rs) and notify clients.
4. The [worker](crates/server/src/worker.rs) runs the selected adapter. Its [progress writes](crates/server/src/worker/sink.rs) check that the turn is still current. A reconnecting client reads a fresh [snapshot](crates/server/src/threads/views.rs).

Find file and Git operations in [projects](crates/server/src/projects/), conversation state in [threads](crates/server/src/threads/) and pairing, replication and remote commands in [devices](crates/server/src/devices/). The [store](crates/server/src/db.rs) owns the database connection. [Local rows](crates/server/src/db/local.rs) stay on one device. [Replication](crates/server/src/db/replica.rs) verifies and merges signed records from peers.

## Change the API

Pair the request and result types in [the protocol](crates/protocol/src/methods.rs), then bind the handler in [the registry](crates/server/src/api/registry.rs). The same definitions drive HTTP discovery, CLI inspection and the [method reference](https://code.lil.tech/api). Keep the [client fixtures](fixtures/) and [HTTP tests](tests/http.rs) in step.

Inspect the compiled contract without a running server. In a full repository checkout, the second command checks the site’s public metadata.

```sh
target/debug/lil-code api export
target/debug/lil-code api export | node ../site/scripts/import-api.mjs --check
```

## Additional checks

These checks run separately from the workspace suite. The two-host checks use authenticated device connections. The HTTP API stays on loopback.

| Check | Environment |
| --- | --- |
| [Terminal frontend](tests/terminal_cli.py) | Local nested pseudoterminal. Pass `target/debug/lil-code` as the argument. |
| [Pairing and forwarding](tests/hosts.py) | Two reachable private IPv4 addresses and a second build over SSH |
| [Remote control](tests/remote_hosts.py) and [scripted workers](tests/remote_agents.py) | Two hosts over SSH or a Lima guest |
| [Installed providers](tests/installed.py) | Linux, nested user namespaces and a local model fixture |
| [Service lifecycle](linux/verify.py) | Disposable Linux user with Python 3.11+ and systemd |
| [Live sign-in](tests/live.py) and [paired inference](tests/live_pair.py) | Explicit opt-in and a signed-in provider CLI. Model requests can incur charges. |
| [Live Linux build](tests/live_linux.py) | Same opt-in as paired inference. The signed-in host proposes a fix. The test client runs a fixed C build on a disposable Linux peer with `cc` over SSH or Lima. |
| [Live Linux tool](tests/live_mcp.py) | Use `--allow-inference` with a signed-in Codex or Claude CLI and a disposable Linux peer with Python 3 and `cc`. The model starts one approved build through the MCP bridge over SSH or Lima. |
