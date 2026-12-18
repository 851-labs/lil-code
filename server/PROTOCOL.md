# Lil Code HTTP API v1

The Rust server owns the profile, projects and execution. CLI, Mac and independent clients use the same loopback HTTP interface. This is a development build. See [discovery samples](fixtures/discovery.json) and [typed messages](protocol/src/lib.rs).

## Connect

From `server/` run `cargo run -- serve --profile /absolute/private/profile`. Choose a new directory outside your projects. Supply the profile passphrase at the prompt. Subsequent starts must use the same passphrase. The terminal displays the loopback URL and a private, process-scoped owner token.

For a launcher, use `serve --profile PATH --port 0 --passphrase-stdin --print-token`, send one line on private stdin, then read one JSON line containing `url` and `token` from private stdout. Never log either pipe. An existing profile directory must be owned by the current user with mode 0700. SQLCipher encrypts the SQLite database. Startup fails if another server owns the profile.

Set `LIL_CODE_URL` and `LIL_CODE_TOKEN` for the CLI in a private session.

```sh
lil-code api list
lil-code api describe turn.start
lil-code api describe project.register --json
lil-code api call project.list
lil-code api call project.register '{"requestId":"r1","path":"/tmp/demo","trusted":true}'
lil-code api events
```

Use an existing folder. Explicit trust allows execution. Registration defaults to untrusted. `project.bind` sets a path and trust on just this device. The server never prompts a client for provider credentials during discovery.

## Wire format

POST a JSON object to `/v1/<method>` with `Authorization: Bearer <token>` and `Content-Type: application/json`. The success body is the result object. Keep requests within 1 MiB. Native callers only. Requests with an Origin header are refused. The CLI accepts a JSON object or `-` to read stdin. It prints JSON for calls and returns nonzero on errors.

- `server.hello` returns the major version, device ID, capabilities and size limit.
- `api.list` returns method summaries and grants. `api.describe` accepts `{"method":"project.register"}` and returns input and result JSON Schemas plus an example. This is the installed server's authoritative method list.
- Supply a fresh `requestId` for mutations. Persist the ID and exact input before sending. Repeat both on the **same server profile with the same client identity** after a lost reply. The encrypted receipt and change commit together. Changed input yields HTTP 409 `request_conflict`. IDs remain reserved across restarts.
- Application errors have shape `{"error":{"code":"forbidden","message":"This client cannot perform that operation"}}`. Expect 400 for invalid input, 401 for authentication, 403 for access, 404 for missing resources, 409 for conflicts and 500 for internal errors. Handle transport errors and 413 separately.
- Use `client.issue` as owner to grant a client any of `read`, `run`, `approve`, optionally limited to one `projectId`. Protect the returned token like a password. `client.revoke` takes the `clientId` and terminates the stream. Issued credentials survive restart. Owner tokens rotate. A client token grants no device membership. Provider runs require explicit consent. Supply both a project and an account ID when issuing a run grant to enable that one account.

## Live refresh

GET `/v1/events` with the same Authorization header. Wait for the SSE `ready` event, then read snapshots. Coalesce `changed` notifications while a read is outstanding and refresh once more if anything arrived during the read. An empty payload object means refresh all accessible state. On reconnect always repeat the initial reads. No replay cursor is required.

[The Python example](examples/watch.py) uses only the standard library and this public interface. Run `python3 -I -B examples/watch.py THREAD_ID` with a read token. It emits JSON lines for the most recent turn and the saved review. Add `--interactive` and an approve grant to answer individual requests. Keep the terminal private. The output can include code, paths and tool results.

## Accounts and preferences

Owners use `account.save`, `account.remove` and `preferences.set`. Read with `account.list` and `preferences.read`. Project-limited clients cannot read these global settings. Use private stdin for credential-bearing calls. Account responses expose credential status only.

## Threads

[Thread fixtures](fixtures/thread.json) and [message types](protocol/src/threads.rs) cover the start, follow-up, approval and changes flow. Sample IDs stand in for the IDs returned by the server.

1. Register a trusted directory. Call `thread.start` once with its `projectId`, a new request ID, `agent: "fake"` and `prompt: "ask"`. Local and read access are the defaults. To create a detached Git worktree use `"location":{"kind":"newWorktree","base":"HEAD"}`. Set `"access":"edit"` for a writable checkout.
2. Use the returned `threadId` with `thread.read`. Watch for changes and reload. To page back, pass the returned `before` number until it is null.
3. When waiting, display the specific action, directory and agent. Answer only after a user decision with `approval.respond` using the pending thread, turn and approval IDs plus `allowOnce` or `deny`. Requests expire after five minutes. A stale or withdrawn request needs a fresh read.
4. After completion use `turn.start` for a follow-up. Fake prompts echo in chunks, `wait` streams one item and waits for `turn.cancel`, and `crash` fails predictably. Only the thread’s owner can execute, cancel or answer approvals.
5. Use `changes.diff` to read a saved review. An unavailable review differs from a clean one. Worktrees remain on their owner device.

## Provider and device trust

Providers are disabled until the owner supplies trusted executables with `--codex` or `--opencode`. Network access for those processes and their tools requires `--provider-network`. Use a named account with a portable, authorized OpenAI API key. Provider login caches, browser sessions and refresh tokens are outside this protocol. Never put a key in command arguments.

OpenCode targets ACP v1 and the OpenCode v2 [ordered permission format](https://opencode.ai/docs/permissions/). Choose an advertised `openai/` model explicitly. The [upstream ACP runner](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/cli-rs/crates/acp/src/lib.rs#L103-L115) starts a [separately authenticated local service](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/cli-rs/crates/service/src/standalone.rs#L40-L74). On macOS, its loopback listener requires network opt-in. The worker gets the selected account key through its private environment. Its tools may inherit that key. Only grant provider execution for trusted projects and tools. Project configuration is disabled. The adapter denies permanent grants, ambiguous edits and unverified patches.

The peer listener defaults to loopback. To connect machines use a reachable, stable IPv4 address and UDP port with `--peer-bind` on each machine. The HTTP listener stays on loopback. Use `--offline` with an existing profile to disable device connections.

The CLI uses the same API. Run `lil-code pair invite` in a private terminal on the founder. Scan the QR in a compatible client or type or paste the code at `lil-code pair join` on the other device. Private launchers can use `pair invite --code-only` and `pair join --code-stdin` with protected pipes. Never put codes into shell history or logs. Issuing a new invitation replaces the previous one.

Only the founding device can call `device.invite` or `device.revoke`. Scan the returned QR or pass its private code to `device.join` on a fresh device within five minutes. Each full member receives all current and future supported credentials and shared history. Any member can forward records to another member. No relay or cloud store is configured. Revocation takes effect as devices learn the new membership. It cannot erase previously received data. Rotate exposed provider keys separately.
