# Lil Code server

[Run the server](https://code.lil.tech/server) · [CLI](https://code.lil.tech/cli) · [HTTP protocol](https://code.lil.tech/protocol) · [API reference](https://code.lil.tech/api) · [Build a client](https://code.lil.tech/build-a-client)

The Cargo workspace builds one executable, `lil-code`. The CLI, Mac app and third-party clients use the same HTTP API.

| Crate | Responsibility |
| --- | --- |
| [agents](crates/agents/) | Codex, Claude Code, ACP and scripted agent adapters |
| [cli](crates/cli/) | Commands, foreground server, terminal attachment and the [Linux service](crates/cli/src/service/) |
| [client](crates/client/) | Typed requests and server-sent events over loopback HTTP |
| [projects](crates/projects/) | File access, protected paths, Git, patches and worktrees |
| [protocol](crates/protocol/) | Wire types, method signatures, permissions and discovery |
| [runtime](crates/runtime/) | Authenticated commands, permissions, turn ownership, scheduling and change notifications |
| [sandbox](crates/sandbox/) | Process and filesystem isolation on macOS and Linux |
| [server](crates/server/) | Loopback listener, HTTP requests, error responses and server-sent events |
| [sessions](crates/sessions/) | Worker reservations, idle eviction and shutdown |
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

## Follow a request

1. The CLI starts the [loopback listener](crates/server/src/lib.rs). The [HTTP adapter](crates/server/src/http.rs) passes the token, method and JSON to the runtime.
2. The [dispatcher](crates/runtime/src/api.rs) checks access and looks up prior requests. The [registry](crates/runtime/src/api/registry.rs) connects each [protocol definition](crates/protocol/src/methods.rs) to a handler. The [route](crates/runtime/src/api/route.rs) uses the same Rust types for the handler and the published schemas.
3. A [local write](crates/runtime/src/commit.rs) saves its result with the database changes before launching work or notifying clients. [Git edits, worktree removal and terminal resizing](crates/runtime/src/commit/host.rs) reserve the request ID first. After an uncertain result, refresh the affected state. The server keeps the request ID reserved across restarts.

Check the published descriptions against the built binary with `target/debug/lil-code api export | node ../site/scripts/import-api.mjs --check`.

Run `target/debug/lil-code api openapi` to write OpenAPI 3.1 JSON to stdout. Both exports run offline. The [contract test](crates/cli/tests/openapi.rs) compares every operation, example and schema with the registry. Method names determine the generated names, so `turn.start` becomes `turnStart` with `TurnStartInput` and `TurnStartResult`. The document preserves nullable fields and unsigned ranges. Keep language-specific conversions in the consuming client.

## Accounts and conversation access

Check `server.hello.capabilities` for `conversationAccess`. The [thread contract](crates/protocol/src/threads.rs) and [grant checks](crates/protocol/src/grants.rs) define the client inputs.

1. Reuse a subscription from `account.list` or create one with `account.save`, `agent` and `auth: "subscription"`. Bind the existing local sign-in once with `account.bind`. Check `agent.inspect` with the agent and account ID. Wait for `ready: true`. This local check needs neither a folder nor a model turn. The provider can still reject an expired session. Recover `reauthenticationRequired` or a turn's `reauth_required` through the official provider. Request optional quota data separately with `includeUsage: true`.
2. Keep a separately billed Codex API key on its own `auth: "apiKey"` account. Never switch billing when a login fails. `keyConfigured` means a key is present. Use `auth: "none"` for the built-in test agent.
3. Send `requestId`, `accountId` and `prompt` to `thread.start`. The account selects the agent. Omit `projectId` for a folderless chat. Add and list projects independently with `project.register` and `project.list`. Each conversation can belong to one project. The same account works in several projects.
4. Every new conversation defaults to `access: "none"`, including those in a project. In a trusted project, `read` permits listing, search and reading. `edit` adds edits and offline commands with separate approval for each operation. A new worktree requires project access.
5. Send the desired `access` and last seen `expectedHeadTurnId` with `turn.start`. Omission keeps current access. Reload on `stale_turn`. Changing access starts a fresh provider session within the same conversation. A queued request retains its original access. A retry uses the narrower of the selected and current permissions. Forks and rewinds start with no access.

### Browsing projects and conversations

Keep one conversation list across agents and hosts. A new draft can select a host, an optional project and a local checkout or worktree. Opening an existing conversation keeps its original account, owner, project and checkout. The owner can register projects before connecting an account.

| Client grant | Visibility and actions |
| --- | --- |
| Unfiltered `read` | All conversations, projects, shared layout, preferences and account metadata. Issue only to a client trusted with this history. |
| Filtered `read` | One project, one account’s folderless conversations, or the exact account and project pair. An account filter also limits attachment reads to the client’s own uploads and attachments in visible conversations. No global section names or grouping. |
| Add `organize` to either reader | Rename, pin, archive or restore visible conversations through `thread.update`. Only unfiltered organizers can change grouping, edit sections or use `placement`. |

Neither `read` nor `run` alone permits organization. Other scope combinations with `accountId` require `run`. Keep sending, approvals and checkout permissions separate. Only the owner or a fully paired machine can start subscription work or change an existing conversation’s access. A disconnected account’s history remains readable.

**Select from the cache and refresh in the background.** Check `client.current` and subscribe to events before loading data. Read `thread.list {"includeArchived":true}` once across the grant and `project.list` for labels. An unfiltered reader can also call `sidebar.read {}`. Key the cache by profile and authorization. Load `thread.read` for the selection. Never block selection on server startup, login checks, agent inspection or pending writes. Coalesce refreshes on change, reload after reconnect and discard inaccessible data on revocation.

The [layout](crates/protocol/src/sidebar.rs) and summaries are separate snapshots. Match by `threadId`, skip unresolved IDs and display each thread once. Archived rows take precedence over pins, then ordered sections. Group the rest by `none`, `project` (`projectId`, including no project) or `host` (`ownerId`). Preserve empty sections. Unpinning or restoring a conversation reveals its section again.

**Organize by ID.** Use `sidebar.group`, `section.create`, `section.rename`, `section.move` and `section.delete`. Deletion retires the section and keeps the conversations. For a drag, send `thread.update` with just `requestId`, `threadId` and `placement`. Restore archived rows before dragging.

| Placement | Effect |
| --- | --- |
| `{"kind":"section","sectionId":"s1"}` | Unpin and move to that section. |
| `{"kind":"pinned"}` | Pin while keeping any underlying section. |
| `{"kind":"default"}` | Unpin and leave the section. |

For a specific position, add `beforeThreadId` inside the placement with the ID of a visible neighbor in the destination section or pins. Use `beforeSectionId` with `section.move` to reorder sections. Omission appends.

Retry the exact request after uncertain delivery. On `stale_placement` or a missing section, refresh before submitting a new move with a new ID. Paired devices sync layout changes using the same signed records as preferences. Use matching builds for paired tests. Discover available methods and example inputs with `lil-code api list` and `lil-code api describe section.move`.

### Discovery and storage

`agent.list` reports tools configured for the running server and supported platform. It performs no disk scan or login check. `localLogin` in `account.list` records a binding to this machine’s CLI. Only the owner can call `agent.inspect` to verify readiness. A Mac can have a CLI installed while an attached server has no executable configured for it.

The encrypted profile stores named accounts and a private binding to one active local sign-in per provider. Fully paired machines replicate account metadata, saved portable API keys, preferences, project identities and conversation history. CLI credentials stay with the provider on each host. Bindings, checkout paths and trust stay local.

OpenCode v2 needs `--opencode`, an OpenAI API key and an explicit supported `openai/…` model. Owner inspection rejects v1. Gemini CLI and Antigravity appear only when configured with `--gemini` or `--antigravity`. Both require a Gemini key and an explicit supported model. Their chats are local and folderless with no tools. Antigravity can make an additional title request. Use `--provider-network` and separate `apiKey` accounts for these billed services.

### Worker lifetime

The server starts providers on demand. Up to four compatible chats can share a Codex process. OpenCode shares only folderless chats. Claude Code, Gemini CLI and Antigravity keep separate processes per chat. A changed login, caller, account, permission, checkout, model or executable prevents reuse across that boundary. Claude Code checks the sign-in again before each reuse. If a Mac sign-in supplies no stable identity, the server starts a fresh process and replays the conversation. Direct checkout access ends with the turn.

The [session manager](crates/sessions/) admits up to 16 active conversations and keeps up to four idle conversations for 60 seconds. When the idle process estimate exceeds 1 GiB, it waits two seconds for a burst to finish, then evicts the least recently used entries until they fit. Shared processes count once. Actual memory can be higher, especially during active work.

After a lost connection, read the conversation and reuse the exact request ID and payload to recover a receipt. The server never automatically resubmits a prompt after uncertain delivery. If a shared process dies, several active turns can fail together. A new message can resume a verified session. If the provider cannot reopen it, expect `resume_unavailable`. Use fresh development profiles to compare builds. Older Codex and OpenCode chats can lack the new local worker references.

## Tests

The [benchmarks](crates/cli/tests/system/bench/) measure conversation refreshes, first visible text, completed turns, concurrent chats, memory and recovery through the real HTTP and event APIs.

Each crate owns its tests. Keep checks of private details in a `#[cfg(test)]` module under `src/`. Exercise public behavior in named integration tests under `tests/`, such as [peer connections](crates/transport/tests/peers.rs) and [turns without HTTP](crates/runtime/tests/turns.rs).

Run one suite with `cargo test --locked -p lil-code-transport --test peers`. The [Cargo workspace tests](crates/cli/tests/workspace.rs) check for an integration target in each crate and a single executable. The CLI can depend on the client, protocol and server crates. The runtime owns the rest of the application.

The [CLI integration tests](crates/cli/tests/) run the executable with temporary profiles and scripted providers. Install Python 3.9+ and Node.js. Provider tests use `sandbox-exec` on macOS or Bubblewrap with unprivileged user namespaces on Linux. The [MCP bridge test](crates/cli/tests/mcp.rs) exercises the [public download](https://code.lil.tech/examples/mcp_stdio.py) from a full repository checkout.

[System tests](crates/cli/tests/system/) cover terminal attachment, pairing, remote execution and live providers. Run two-host checks from `server/` with the same source revision on both hosts. Live inference requires `--allow-inference` and can incur charges.

For subscription project QA without a login, run `cargo test --locked -p lil-code --test devices subscription_project_across`. An offline CLI fixture requests real operations on a temporary worktree. The test denies a creation, approves an edit and runs `node --test` in a disposable copy. It also checks the patch, restart, cancellation and revocation.

For [two-machine project QA](crates/cli/tests/system/project_iroh.py), build the CLI on both hosts. Run the owner on Linux with Rust, Node.js and Bubblewrap. Enter its one-time invitation privately on the controller. The controller runs a temporary managed service without a provider. Both HTTP endpoints stay on loopback. Only the authenticated Iroh link crosses machines. The test switches one worktree from edit to read to no access, rejects stale messages and restores editing only on explicit request.

```sh
# Linux owner with a compiled fixture and an empty temporary home
python3 -IB crates/cli/tests/system/project_iroh.py owner --bind "$HOST_IP" --agent codex
# Controller
python3 -IB crates/cli/tests/system/project_iroh.py controller --bind "$CONTROLLER_IP" --agent codex
```

Repeat with `--agent claude` on both sides. Linux uses a private, synthetic login directory. On macOS only the official signed Claude binary can receive a Keychain grant. Run `cargo test --locked -p lil-code-runtime claude_project_runs_node_tests` to check the actual adapter and approvals with networking and login access disabled.

To check the API key path on Linux without a real key, use `python3 -IB crates/cli/tests/system/installed.py --codex /path/to/codex --opencode /path/to/opencode2`. The harness uses synthetic credentials and a loopback model in a separate network namespace. It covers an approved command, a folderless conversation, restart, sign-in failure, quota and retry. Tested with Codex 0.179.0 and OpenCode 2.6.5. A provider that omits the tool name cannot receive approval.

Use `python3 -IB crates/cli/tests/system/live.py --managed --agent codex --executable /absolute/path/to/codex --inspect-only` to check a local sign-in. Substitute `claude` and its executable for Claude Code. Replace `--inspect-only` with `--allow-inference` for two short turns across a restart and a cancellation check. Each test creates its own profile.

The [Codex and Claude check](crates/cli/tests/system/live_workspace.py) uses six live subscription turns in one temporary profile. Each provider starts a folderless chat, reads a project file and continues its chat after a restart. The test also verifies account and project filters, disconnect and revocation. Use trusted native executables with active subscription sign-ins.

```sh
python3 -IB crates/cli/tests/system/live_workspace.py \
  --binary target/debug/lil-code \
  --codex "$(command -v codex)" --claude "$(command -v claude)" \
  --allow-inference
```

For the [packaged subscription check](crates/cli/tests/system/live_projects.py), set `APP` to a verified Mac app. Each provider uses three live turns and a separate temporary project and service. Add `--composer` for seven turns per provider covering a folderless start, two projects, scoped readers and permission changes in both directions. Omit one provider flag to test only the other.

```sh
python3 -IB crates/cli/tests/system/live_projects.py \
  --binary "$APP/Contents/Helpers/lil-code" \
  --codex "$(command -v codex)" --claude "$(command -v claude)" \
  --allow-inference
```

The test approves one exact file change and one offline Node test command. It denies a second file, then disconnects only the temporary profile’s account binding during a pending request. It verifies isolation between profiles, rejection of late decisions and the original receipt and saved review after restart. No API key is supplied. Local sign-in detection does not guarantee that a provider will accept the turn.

To test [direct Iroh control](crates/cli/tests/system/live_iroh.py) without SSH, run one command on each host using private IPv4 addresses. The owner process can run unattended. Pass its one-time invitation privately to the controller on stdin. Keep it out of logs.

```sh
# Execution host
python3 -IB crates/cli/tests/system/live_iroh.py owner --bind "$HOST_IP" --agent codex --executable /absolute/path/to/codex --allow-inference
# Controller
python3 -IB crates/cli/tests/system/live_iroh.py controller --bind "$CONTROLLER_IP" --agent codex --allow-inference
```

Repeat with `claude` and its executable for Claude Code. Both services use disposable profiles. The default chat check covers a reply, a follow-up that needs the first answer, duplicate requests, cancellation and revocation.

To verify approved file edits and commands, add `--project` to **both** commands. The execution host needs Git, Node.js and a native subscription sign-in. The controller can use a packaged helper via `--binary "$APP/Contents/Helpers/lil-code"`. Use only the invitation from the temporary test owner.

For a fresh Linux guest, add `--authorize` on **both** sides. This checks cancellation and replay, opens the provider's own approval page in the Mac browser and verifies that another attempt cannot replace the login. Use a disposable Linux OS user. The provider's native sign-in outlives a temporary server profile. Sign out the test user or discard the guest afterward.

The controller starts one turn in a new worktree. It approves only the expected one-line edit and `node --test demo.test.mjs` in an offline copy. Both sides verify the test results and saved patch. The owner checks that the original checkout stayed clean and the test’s temporary write vanished. A repeated start or approval must return the same receipt. The revoked controller must receive an explicit refusal.

For tests with SSH or Lima fixture setup, set `--peer-dir` to the peer’s absolute `server/` path. Use `--managed` to start detached servers on both machines in [live_pair.py](crates/cli/tests/system/live_pair.py) and [live_linux.py](crates/cli/tests/system/live_linux.py). The former sends a turn from the peer to a local provider. For Linux inference, pass `--linux-executable PATH` to the latter. The controller sends the turn over Iroh. The test helper runs the separate compiler checks. [live_mcp.py](crates/cli/tests/system/live_mcp.py) checks a direct CLI calling one approved Linux build tool. Use `--help` for connection options.

Run the [Linux service test](crates/cli/tests/system/linux_service.py) only in a disposable VM with systemd and Python 3.11+. It installs, upgrades and removes the background service for the current user. Optional `--codex` and `--claude` paths exercise offline provider detection across upgrades.

### Compatibility checks

Run these checks from `server/` in a checkout with Git history. The [version test](crates/cli/tests/system/versions.py) runs each earlier CLI against the current server and the reverse with temporary profiles and the fake agent. The five HTTP v1 builds cover the first 27 methods, a build before steering, a build with strict catalog decoding and the last contracts before explicit account billing and composer permissions.

```sh
cargo build --locked
cargo test --locked -p lil-code-client --test compatibility
cargo test --locked -p lil-code-transport unknown_device_protocol
cargo test --locked -p lil-code-runtime incompatible_device
cargo test --locked -p lil-code-store incompatible_profile
cargo test --locked -p lil-code --test service_lifecycle
lab=$(mktemp -d)
for rev in 50882560 7f48b8cc 5662e7ba a7f16b0 a54c710; do
  mkdir "$lab/$rev"
  git -C .. archive "${rev}:server" | tar -x -C "$lab/$rev"
  cargo build --locked --manifest-path "$lab/$rev/Cargo.toml" --target-dir "$lab/$rev/target"
done
python3 -IB crates/cli/tests/system/versions.py \
  --first "$lab/50882560/target/debug/lil-code" \
  --before-steering "$lab/7f48b8cc/target/debug/lil-code" \
  --older "$lab/5662e7ba/target/debug/lil-code" \
  --before-accounts "$lab/a7f16b0/target/debug/lil-code" \
  --before-composer "$lab/a54c710/target/debug/lil-code"
```

- **HTTP clients** can call [`Client::discover`](crates/client/src/discovery.rs) to check the API major, features, methods and available grant. Older servers may omit `client.current`. Inspect optional inputs through `api.describe`. The [v1 checks](crates/runtime/tests/discovery.rs) cover discovery, project and thread lists, thread reads, basic starts, cancellation and approval decisions.
- **Typed responses** tolerate added fields on structs. Unknown enum values and malformed states fail decoding. Tagged enum payloads keep their own validation. Raw JSON preserves unfamiliar data. After an unreadable success, refresh before retrying. Keep the original client, method, request ID and complete input, including explicit nulls.
- **Profiles** use schema 3 to record the account’s billing method and each turn’s permissions. The version test verifies restart and receipt replay on the current build. The store refuses incompatible profiles without migrating them. Shut down the original build cleanly before copying a profile. Use a separate profile for development.
- **Paired servers** use a separate `lil-code/device/2` connection. Tests reject earlier and unknown versions during the handshake. HTTP discovery alone cannot establish peer compatibility.
- **Earlier servers** can be checked with `service discover --external` or reused with `service ensure --external`. Pipe one private JSON line with a trusted loopback `url`, scoped `token` and expected `deviceId`. Both commands check HTTP v1, thread methods and read permission when available. Neither starts, registers or stops a process. The version test repeats these probes while an approval is pending.

### Local process tests

The [lifecycle suite](crates/cli/tests/service_lifecycle.rs) runs real CLI processes on macOS and Linux. Use a dedicated temporary profile. No installation or login registration is involved.

- `service discover --profile PATH` inspects an absolute path without creating files. It reports `vacant`, `stale`, `occupied`, `starting` or `ready`. An occupied profile can belong to a foreground or systemd server. Use an explicit external session for those servers.
- `service ensure --profile PATH` takes a private JSON line on stdin. Keep a fresh random 32-byte `controlKey` per profile in the caller’s secret store and send it as unpadded base64url. Include a separate `passphrase` to permit launch. A running instance only receives the control key. A successful command returns `started`, `instanceId`, `deviceId`, `version`, `url` and `state`. On an uncertain outcome, rediscover.
- For a subscription, add `--codex /absolute/path/to/codex` or `--claude /absolute/path/to/claude` and `--provider-network` to each launch. You can supply both. Bind the [local sign-in](https://code.lil.tech/accounts#using-a-local-sign-in) to the matching account. A fresh profile defaults to loopback device transport. Use `--peer-bind ADDRESS:PORT` for a private device network. The profile remembers the device endpoint. The HTTP API always stays on loopback.
- Linux uses the native Codex and Claude Code binaries. Codex keeps its usual `~/.codex/auth.json`. Only Claude Code manages its [separate sign-in directory](https://code.claude.com/docs/en/authentication) at `~/.local/share/lil-code/claude`. Keep it private and outside every profile and project. The ordinary `~/.claude` directory stays outside the sandbox.
- To reattach, omit launch options or supply the same set. The service checks requested settings after authentication. A mismatch leaves the running instance unchanged. Stop the idle instance explicitly before changing settings. The caller retains the options across restarts.
- If the owner omits both `agent` and `accountId`, the server can use a default subscription. An API-key default returns `invalid_params` until the caller explicitly supplies its `accountId`. With no selection or defaults the server runs the offline test agent.
- A full member can use the execution machine’s bound subscription. From the controlling owner session call `remote.thread.start` with `ownerId` and the ordinary thread inputs. Use `remote.turn.start` or `remote.turn.cancel` for subsequent turns. Both servers must be reachable over Iroh. The execution machine keeps its sign-in.
- The provider runs in an empty directory. The owner handles bounded file reads, one approved revision at a time and offline test commands. A command approval has `isolatedCopy: true` and `network: false`. Its `cwd` identifies the selected source checkout. Command writes are discarded. The CLI needs [isolated dynamic tools](https://github.com/openai/codex/blob/def35dcf1e9d26e96d542cbe87d9db15d088cb6b/codex-rs/app-server/README.md#isolated-dynamic-tools-experimental) for Codex projects. Follow-ups replay bounded completed messages from this branch.
- Claude projects require [restricted CLI mode](https://code.claude.com/docs/en/cli-reference) and the [SDK MCP channel](https://github.com/anthropics/claude-agent-sdk-python/blob/a1ee24436e8d3e16ef8ae070d48df18142621372/src/claude_agent_sdk/_internal/query.py#L883-L916). Built-in tools stay disabled. Each call must match an item announced by the active session. The six operations are `list_files`, `search_files`, `read_file`, `create_file`, `write_file` and `run_command`. Protocol checks used Codex 0.179.0 and Claude Code 2.1.352 with isolated loopback model fixtures. This checks tool exchange independently of a real subscription.
- `service api --profile PATH --instance ID call METHOD -` accepts a line containing only `controlKey` in a JSON object, then an API request on stdin. This is an owner operation. Use `client.issue` to give an app a scoped bearer. Never share the control key or include it in command arguments.
- `service stop --profile PATH --instance ID` takes the same private control line and checks active work in the named process. Closing a client leaves the server running. A bare `service stop` still targets the installed Linux user service.

### Paired Linux sign-in

Start with configured, reachable servers. A Linux provisioner can feed a private, single-use Mac invitation to `lil-code service pair join --code-stdin`. For a managed profile, put `--profile PATH --instance ID` after `pair` and pipe the private control line before the invitation. The reverse direction also works. Pair only machines you trust with the entire group.

On the Mac, select the Linux `deviceId` from `device.list` and a named subscription account from `account.list`. Run once per provider with the local owner session.

```sh
lil-code login --owner "$LINUX_DEVICE_ID" --account "$ACCOUNT_ID"
# Managed profile, with the private control line on stdin
lil-code service login --profile "$PROFILE" --instance "$INSTANCE" --owner "$LINUX_DEVICE_ID" --account "$ACCOUNT_ID"
```

Clients check `remoteLogin` and call `remote.login.start` with `ownerId`, `accountId` and `requestId`. Poll `remote.login.read` with the returned `loginId`. Open the one-use loopback `launchUrl` once while `waiting`. Only `connected` confirms success. Use `remote.login.cancel` with a fresh `requestId` and the same `loginId` before verification starts. Attempts expire after five minutes. A server restart invalidates pending links. Never log them.

Both servers need support. The Linux CLI owns the sign-in and redeems the one-time browser return over its own provider connection. Iroh carries the browser handoff between the two paired devices. No subscription token syncs. Existing logins and API keys are protected. An occupied callback port, incompatible provider flow or changed membership stops the attempt. Removing a device cuts off remote access. It does not sign the Linux user out of the provider.

### Subscription command checks

Display the exact command with its source checkout. An isolated command preview has exactly five fields. Label its execution directory as a temporary offline copy. Command writes are discarded.

```json
{"kind":"command","cwd":"/project","command":"node --test","isolatedCopy":true,"network":false}
```

The server prepares the copy in a private profile directory before asking for approval. It removes the copy on denial, cancellation or completion. After a crash, the next successful profile unlock checks for abandoned copies and removes them. Only the result carries the copy counts in `sources` with `files`, `bytes`, `dependencyFiles` and `omittedEntries`. Hidden and protected files never enter the listing. An omitted directory counts as one entry.

The owner copies visible text and small PNG, JPEG, GIF and WebP files, preserving the owner execute bit on scripts. The budget is 8,192 entries and 32 MiB with a 256 KiB file limit. Local `node_modules` can supply regular JS, CJS, MJS and JSON files up to 2 MiB each within a separate 8,192-entry, 16 MiB budget. Exceeding that budget leaves those dependencies out. No links, native add-ons, Git metadata, home directory caches or project build products in `target` are mounted. A fresh worktree needs its own dependencies. Use a system-installed runner. A command has 120 seconds and 32 KiB each for stdout and stderr.

Run `cargo test --locked -p lil-code-runtime worker::tests::project` and `cargo test --locked -p lil-code-projects --test files` to check the copy, network isolation and approvals. These tests require no provider sign-in.

### Mac helper upgrades

1. Resolve `Contents/Helpers/lil-code` inside the current bundle on each launch. Use a private profile in Application Support. Run `discover` first. For `ready`, run `ensure` with just the control key and compare the device and instance IDs. Include the passphrase only to start an app-managed profile. Rediscover after a timeout or a change of instance. An authentication or compatibility failure never warrants replacing the service.
2. Keep the control key and passphrase in the controller’s Keychain. To issue a reader, run `service api --profile PATH --instance ID call client.issue -`. Pipe the control line, a newline, then `{"requestId":"unique-id","scopes":["read"]}`. Add `projectId` to limit the reader to one project. Save the returned client ID and token privately. Use the bearer for HTTP and events. Check `server.hello`, `api.list` and `client.current` before loading data. Refresh the lists and open thread after each stream reconnect.
3. On ordinary quit leave the service running. On relaunch reconnect to the compatible instance, even if the bundle changed. `version` is the HTTP major. Save the profile, device and instance IDs when `started` is true. A successful attach proves control-key access but leaves the original launcher unknown.
4. For **Install and Relaunch**, recheck the saved IDs. Only request a stop for the same owned instance. The service checks for work atomically. Wait for a confirmed stop before replacing a managed helper. Defer the install if the instance is busy, changed or uncertain. Leave external and remote services running.

The [upgrade test](crates/cli/tests/system/mac_upgrade.py) checks both a planned install after an idle stop and recovery when the bundle changes during a turn, a pending approval and a live terminal. Run it on a Mac with two trusted helper builds that share a profile format. It uses temporary app directories and a scripted agent. It never runs the Swift app, accesses Keychain or installs an update.

To exercise replacement on one revision, compile the CLI twice with different optimization levels. For a release rehearsal, pass the two compatible helper binaries directly.

```sh
cargo build --locked
lab=$(mktemp -d)
cp target/debug/lil-code "$lab/older"
cargo build --locked --config 'profile.dev.package.lil-code.opt-level=1'
python3 -IB crates/cli/tests/system/mac_upgrade.py --older "$lab/older"
rm "$lab/older"
rmdir "$lab"
```
