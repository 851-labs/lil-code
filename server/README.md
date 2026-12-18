# Lil Code server

The Rust server owns one private local profile. The CLI, native apps and third-party programs speak the same [HTTP and SSE protocol](PROTOCOL.md). A Mac app, cloud account and model subscription are unnecessary for the demo.

For unattended startup see the [Linux user service guide](LINUX.md). The service and foreground server expose the same API.

For a host shell, start the server, register a trusted directory and run `lil-code terminal open PROJECT_ID`. Press Ctrl-] to detach. See [terminal permissions](PROTOCOL.md#use-a-local-terminal) before granting access to other clients.

## Run locally

Use a recent stable Rust toolchain, a C compiler, OpenSSL development libraries and Git. Build from this directory.

```sh
cargo build --locked
export PATH="$PWD/target/debug:$PATH"
lil-code serve --profile /absolute/path/to/a/new/private/profile
```

Choose a profile outside all projects. Set a strong passphrase at the prompt and keep it safe. There is no recovery service. The terminal shows a loopback URL and a private session token. In a second private shell with the binary on its path, read both values without putting the token in shell history.

```sh
read -r LIL_CODE_URL
read -rs LIL_CODE_TOKEN
export LIL_CODE_URL LIL_CODE_TOKEN
lil-code api list
lil-code api describe turn.start
lil-code api call project.list
```

Use the [client walkthrough](PROTOCOL.md#start-a-thread) to start a deterministic turn, quit the CLI and reconnect with [Python](examples/watch.py). Ctrl-C stops the server. A disconnected client leaves the server and its work running. For a provider session, see [using a local sign-in](PROTOCOL.md#using-a-local-sign-in) and [checking agent readiness](PROTOCOL.md#checking-agent-readiness).

## Verify

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

Tests create disposable profiles, synthetic accounts and local Git fixtures. The independent client test requires Python 3.9 or newer. Scripted provider tests need Node.js and the platform sandbox. On macOS the probes use the deprecated `sandbox-exec` utility. Worker launch fails closed when the sandbox is unavailable. On Linux the launcher requires Bubblewrap and unprivileged user namespaces. Provider tests report a skip under `--nocapture` when tools are unavailable. No live model call is part of this suite.

The test entry points are [HTTP and CLI](tests/http.rs), [worktrees](tests/worktrees.rs), [device replication](tests/devices.rs) and [scripted providers](tests/providers.rs). Service tests use loopback. The suite runs headlessly on macOS and Linux. Runtime checks have passed on Apple silicon and in a Debian 13 ARM64 virtual machine with Bubblewrap 0.12. Both the host and guest ran their own server processes.

### Optional headless checks

Build with `cargo build --locked` first. These tests use Python 3.9+ and disposable profiles. They ignore existing Lil Code sessions.

[Direct replication](tests/hosts.py) needs the same server checkout and build on a second host. Supply the two reachable private IPv4 addresses, the absolute path to the remote `server/` directory and an SSH host configured for noninteractive login. Add `--ssh-config FILE` for a separate SSH configuration. SSH controls the test helper. Replicas exchange data directly over UDP. Each HTTP endpoint stays on loopback.

```sh
python3 -I -B tests/hosts.py --local "$LOCAL_IP" --peer "$PEER_IP" \
  --peer-dir "$REMOTE_SERVER_DIR" "$SSH_HOST"
```

The test pairs three profiles. It checks a new synthetic account, an owner-only approval, saved patches and history. The second host restarts and forwards changes between two local profiles that take turns being online. The test also checks that a revoked member stops receiving changes.

The same host options work for two more checks. [Remote execution](tests/remote_hosts.py) exercises both directions with the fake agent, including approval, denial, cancellation, offline errors and durable retries. [Scripted Codex](tests/remote_agents.py) uses a synthetic key with the Node fixture. The owner produces a tool result, restarts, resumes and edits a tracked file. The other host gets the saved patch and keeps its original file. Both tests check revocation.

```sh
for check in remote_hosts remote_agents
do
  python3 -I -B "tests/$check.py" --local "$LOCAL_IP" --peer "$PEER_IP" \
    --peer-dir "$REMOTE_SERVER_DIR" "$SSH_HOST" || exit 1
done
```

Use `--lima INSTANCE` instead of the SSH host to launch the helper in a local Lima guest. For a single-machine test, omit all host options from `tests/remote_agents.py` to start two loopback profiles. Exercise the interactive CLI separately with `python3 -I -B tests/terminal_cli.py target/debug/lil-code`.

The [test for installed providers](tests/installed.py) runs as an ordinary Linux user with Bubblewrap, Python at `/usr/bin/python3` and nested user namespaces enabled. Pass either or both native executables. This check used Codex CLI 0.178.0 and OpenCode 2.6.1.

```sh
python3 -I -B tests/installed.py --codex "$CODEX_BINARY" --opencode "$OPENCODE_BINARY"
```

A private network namespace has only loopback. A test adapter points the installed clients at a local Responses fixture. It supplies a synthetic credential and a fixed `printf` command. The test checks the real tool result, OpenCode’s one-time approval, streamed replies, the model and request count, session recovery after restart and the absence of the synthetic key in profile files.

Use `--inspect-only` in place of `--allow-inference` below to check the local login and count advertised models. This check can contact the provider without sending a model prompt.

For a **live, potentially billable** test, sign in with the selected provider CLI first and supply the absolute path to its native executable. The test uses a fresh Lil Code profile, sends generated text only, follows SSE, checks request deduplication, restarts, verifies recall and cancels the next turn. It disconnects its own binding.

```sh
python3 -I -B tests/live.py --allow-inference --agent codex --executable /absolute/path/to/codex
# On macOS with the signed Claude Code CLI and an unlocked Keychain
python3 -I -B tests/live.py --allow-inference --agent claude --model haiku --executable /absolute/path/to/claude
```

The [live paired check](tests/live_pair.py) uses the same live sign-in and two temporary profiles. It sends a generated text attachment through the local provider, checks that the remote device cannot spend the local subscription and verifies history and attachment bytes on the peer after the owner shuts down. Use only a trusted test host. The peer becomes a full member of the disposable group.

```sh
python3 -I -B tests/live_pair.py --allow-inference --agent codex --executable "$CODEX_BINARY" \
  --local "$LOCAL_IP" --peer "$PEER_IP" --peer-dir "$REMOTE_SERVER_DIR" "$SSH_HOST"
```

## Implementation notes

- [Protocol](crates/protocol/src/lib.rs) contains Serde types and JSON Schemas with no I/O. [Dispatch](src/api.rs) gets its handlers, schemas and examples from one registry. That separation follows [Deadbolt’s protocol crate](https://github.com/anomalyco/deadbolt/blob/6972fd201caf6b24319e4a220a8e36ba2bbc0950/crates/proto/src/lib.rs#L1-L12). The CLI discovery commands follow [Rex](https://www.superlogical.com/rex/docs/automate/server-api).
- [SQLite](src/db.rs) uses SQLCipher, a WAL, full durability and a single transaction for database changes and their receipt. Git and filesystem mutations cannot join that transaction. Check the working tree after an interrupted save or commit. Inspired by [Deadbolt’s commit path](https://github.com/anomalyco/deadbolt/blob/6972fd201caf6b24319e4a220a8e36ba2bbc0950/crates/engine/src/state.rs#L321-L345), notifications and worker launch follow commit. [Replication](src/replica.rs) uses signed rows and logical clocks. The [offline forwarding test](https://github.com/anomalyco/deadbolt/blob/6972fd201caf6b24319e4a220a8e36ba2bbc0950/crates/cli/src/daemon/sim/tests.rs#L465-L507) informed our three-device test. We left out vault-specific logs, remote stores and relays.
- [Worker supervision](src/worker.rs) checks active turn identity before accepting results, following [Rune’s stale-result rule](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-core/src/latest.rs#L14-L27). The [workspace](Cargo.toml) denies ignored must-use results and locks held across await points, as in [Rune](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/Cargo.toml#L663-L676) and [OpenCode](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/cli-rs/Cargo.toml#L11-L21).
- [Transport](crates/transport/src/lib.rs) uses iroh with explicit addresses and authenticated QUIC. [OpenCode’s version and frame limits](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/process-daemon/src/protocol.rs#L12-L22) informed our bounded frames. [Harness Kit’s session references](https://github.com/851-labs/lil-harness-kit/blob/4c17ce6f4932b3249a91615648f9f48c5bfa9fe0/crates/harness-kit/src/events.rs#L8-L16) informed local resume handles. We start an isolated worker per turn and keep the normalized transcript in the server.
- [Sandbox](crates/sandbox/src/lib.rs) lets Codex check [managed preferences on macOS](https://github.com/openai/codex/blob/1009efd55b938f3e7c7e04d2ca19e4e54b2d389d/codex-rs/config/src/loader/macos.rs#L136-L149). On Linux only Codex can start a [nested tool sandbox](https://github.com/openai/codex/blob/1009efd55b938f3e7c7e04d2ca19e4e54b2d389d/codex-rs/linux-sandbox/src/bwrap.rs#L397-L413). Its [reserved directory](https://github.com/openai/codex/blob/1009efd55b938f3e7c7e04d2ca19e4e54b2d389d/codex-rs/uds/src/daemon_directory.rs#L12-L37) lives on a private temporary filesystem. The [OpenCode adapter](src/worker/opencode.rs) disables the [title agent](https://github.com/anomalyco/opencode/blob/a16cfc2336b4e7a1f9ce2f0f9b218eb35c22a222/packages/core/src/session/context.ts#L143-L158) to prevent an additional request to an unselected model.

Development software under the [MIT license](../LICENSE).
