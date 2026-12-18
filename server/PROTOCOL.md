# Lil Code HTTP API v1

The [Rust server](README.md) owns the profile, Git operations and worker processes. A client needs only HTTP, JSON and server-sent events. The CLI, native apps and third-party clients share this interface. No client needs to open the database or launch an agent.

## Connect

Linux clients using the [installed user service](LINUX.md) can run `lil-code service api list` and `lil-code service api call server.hello` without exporting an owner token.

Run `lil-code serve --profile PATH` in a private terminal. Use a new directory outside projects, or a directory owned by the current user with mode 0700. The server prompts for a passphrase of at least 12 UTF-8 bytes. Use the same passphrase on restart. SQLCipher encrypts the profile database. One process can unlock a profile at a time.

A launcher can use `serve --profile PATH --port 0 --passphrase-stdin --print-token`. Write one line to private stdin and read one JSON line containing `url` and `token` from private stdout. The address uses `127.0.0.1` and an available TCP port. Keep both pipes and all credentials out of logs. The owner token rotates on restart.

Set `LIL_CODE_URL` and `LIL_CODE_TOKEN` for the CLI. It contacts only loopback, ignores HTTP proxies and refuses redirects. Inspect the running server before depending on a method.

```sh
lil-code api list
lil-code api list --json
lil-code api describe turn.start
lil-code api describe thread.start --json
lil-code api call server.hello
lil-code api events
```

POST a JSON object to `/v1/<method>`. Send `Authorization: Bearer <token>` and `Content-Type: application/json`. The response body is the result object. Native clients should omit `Origin`. Browser-origin requests are denied. Request bodies are limited to 1 MiB. `api call` accepts a JSON object, defaults to `{}` and accepts `-` to read private stdin.

- `server.hello` returns `version`, `deviceId`, `capabilities` and `maxRequestBytes`. Check for version 1. Breaking changes require a new major version.
- `api.list` returns method names, descriptions, required grants and mutation flags. `api.describe` accepts `{"method":"turn.start"}` and returns `method`, `inputSchema`, `resultSchema` and `example`. Examples use placeholder IDs. See the [discovery fixture](fixtures/discovery.json) and [typed messages](crates/protocol/src/lib.rs).
- Give each mutation a new `requestId` of 1–128 bytes. Persist it and the input securely before submission. After a lost reply retry the same method and input with the same ID, on the same profile and client identity. Database changes and receipts commit together. Filesystem changes, Git operations and external processes cannot share that transaction. After a crash during one of these operations, inspect the current state before issuing a new request. An identical retry returns the original result, even after restart. Changed input returns HTTP 409 `request_conflict`. Pairing reserves its ID before contacting the founder. Receipts are local and currently retained without expiry.
- An accepted turn receipt means the prompt is durable. It does not promise provider completion. A restart marks unresolved local work `interrupted` and drops outstanding approvals. Inspect history before starting another turn. There is no automatic prompt replay.

## Start a thread

Use an existing disposable folder in place of `/tmp/demo`. Set `trusted` only after confirming the local directory. Registration defaults to untrusted. The sample explicitly selects the fake agent so no provider account or network is needed.

```sh
lil-code api call project.register '{"requestId":"r1","path":"/tmp/demo","trusted":true}'
lil-code api call project.list
lil-code api call agent.list
lil-code api call thread.start '{"requestId":"start-1","projectId":"p1","agent":"fake","access":"edit","location":{"kind":"local"},"prompt":"ask"}'
```

Substitute the returned project ID for `p1`. `thread.start` creates the conversation and submits its first prompt in one request. Save both IDs from the receipt, for example `{"threadId":"t1","turnId":"u1"}`. Use `threadId` for the conversation and `turnId` for an individual run.

- **Local** uses the bound directory. **New Worktree** uses `"location":{"kind":"newWorktree","base":"HEAD"}`. The server resolves a local Git ref or commit once and creates a detached worktree. Uncommitted changes remain in the original folder. Failed setup never runs in the original checkout.
- Access defaults to `read`. Request `edit` explicitly. Each thread has one execution owner and at most one active turn. Overlapping directories cannot have concurrent edit turns. Independent worktrees can run concurrently. The server currently admits 16 local turns.
- Prompts must be nonblank and at most 128 KiB. The fake agent echoes in chunks. Its special prompts are `ask` for a simulated approval, `question` for an interactive plan and tool example, `wait` for a cancellable partial answer and `crash` for a predictable failure.
- `project.bind` sets the path and trust on this device. Rebinding or replacing a directory cannot silently move an existing session. `project.update` renames a project. `thread.list` accepts `projectId` and `includeArchived`. `thread.update` accepts `pinned` or `archived`. Archiving preserves history and files.

A Rust caller can serialize the same [typed follow-up](crates/protocol/src/threads.rs) after the previous turn finishes.

```rust
use lil_code_protocol::{Receipt, StartTurn};

async fn follow_up(
    client: &reqwest::Client, url: &str, token: &str,
    request_id: String, thread_id: String, prompt: String,
) -> Result<Receipt, reqwest::Error> {
    let input = StartTurn { request_id, thread_id, prompt, attachment_ids: vec![] };
    client.post(format!("{url}/v1/turn.start"))
        .bearer_auth(token)
        .json(&input)
        .send().await?
        .error_for_status()?
        .json::<Receipt>().await
}
```

Use a loopback-only client with no redirects or proxy. For structured errors, inspect non-success bodies as `lil_code_protocol::Failure` before calling `error_for_status`.

## Send attachments

Upload each file with a project-scoped `run` grant or the owner token. Supply a display name without directories, the exact media type and standard padded base64. No operation resolves a client path or fetches a URL. Use private stdin for sensitive inputs.

```sh
lil-code api call attachment.upload - <<'JSON'
{"requestId":"file-1","projectId":"p1","name":"note.txt","mediaType":"text/plain","dataBase64":"SGVsbG8="}
JSON
lil-code api call thread.start '{"requestId":"with-file","projectId":"p1","agent":"fake","prompt":"Read this","attachmentIds":["FILE_ID"]}'
lil-code api call attachment.read '{"attachmentId":"FILE_ID"}'
```

Replace `p1` and `FILE_ID` with the actual project ID and returned `attachmentId`. The upload returns the attachment ID, project and owner IDs, name, media type and byte length. Uploads with identical names, media types and bytes on the same device and project reuse the same ID. A run-only client may attach files it uploaded. Reusing another client's file also requires `read` for that project.

The `thread.start`, `turn.start` and `queue.add` methods accept up to four distinct `attachmentIds` from the thread’s project, alongside a nonblank prompt. Limit each turn to 768 KiB combined, including at most 128 KiB of text attachments.

- **Text** accepts up to 64 KiB of UTF-8 `text/plain` per file. Every adapter receives the named text after the prompt.
- **Images** accept static `image/png` or `image/jpeg` up to 512 KiB per file and 2048 pixels per side. Only Codex receives image parts, inline as data URLs. A particular provider model can still reject images.

A user item’s optional `attachments` array holds metadata only. With `read`, call `attachment.read` to get `attachment` metadata and `dataBase64`. On a replica a reference becomes visible after its signed file arrives. Refresh after the next change or reconnect. Uploaded bytes, including embedded metadata and unused uploads, persist and replicate to every full member. Remove sensitive content and location metadata before uploading.

## Watch and reconnect

GET `/v1/events` with the same bearer token and a read grant. The stream contains refresh notifications. Text, actions and tool output come from the current snapshot.

```text
event: ready
data: {}

event: changed
data: {"projectId":"p1"}

event: changed
data: {}

```

1. Wait for `ready` before the first read. Load `project.list`, `thread.list` and the selected `thread.read`. Subscribe again after interruption and repeat these reads. No event replay cursor is required.
2. Refresh the affected project on `changed`. An empty object means refresh all accessible state, including after a slow subscriber falls behind. If a change arrives during a read, schedule a further read. Replace items by ID to avoid repeating streamed text.
3. `thread.read` returns `thread`, `turns`, `items`, `pending`, `seq` and `before`. Items are ordered by turn and position. `seq` is a local sequence, unsuitable for comparing devices. Request 1–100 turns with `limit`, default 20. Pages target 8 MiB and keep a single turn intact. Pass the returned `before` as the exclusive upper bound for the next page until null.

The [Python example](examples/watch.py) uses only the standard library. Run `python3 -I -B examples/watch.py THREAD_ID` with a read token. Add `--interactive` and an approve grant to decide individual requests. Its JSON output may contain private code and tool results.

## Plans, tool activity and questions

On SSE `ready` or a relevant `changed`, refresh `interaction.read` alongside `thread.read`. Omit `turnId` for the latest turn. Replace the [activity snapshot](crates/protocol/src/interaction.rs) on each read. Replay its ordered `events` from the beginning. Each `planUpdated` replaces the checklist. Match `toolStarted`, `toolUpdated` and `toolEnded` by `toolId`. Progress is coalesced. Read filtered tool output in the transcript.

The fake prompt `question` offers two formats. Substitute the actual IDs from `pending` before answering.

```sh
lil-code api call interaction.read '{"threadId":"t1"}'
lil-code api call question.respond '{"requestId":"question-1","threadId":"t1","turnId":"u1","questionId":"q1","answers":[{"fieldId":"1","value":"Brief"}]}'
```

Only the owner device exposes a live question. Submit one exact option label per field, or up to 4096 UTF-8 bytes of nonblank text when `allowText` is true. To continue without answering, call `question.dismiss` with the same IDs, a fresh `requestId` and no answers. Questions expire after at most five minutes. Refresh on `stale_question`. Answers never grant tool permissions. Completed `questionAnswered` entries sync with turn history, so keep secrets out of answers. Codex with a portable key supports ordinary questions. Local sign-in sessions remain tool-free. Secret requests and app permission prompts are declined. OpenCode supports ACP plans and tool updates.

## Approve, continue or stop

`running`, `waiting` and `stopping` are active. Terminal states are `completed`, `cancelled`, `failed` and `interrupted`. Only the owner device accepts execution commands or exposes pending actions. A replica can show the last known status while the owner sleeps.

Display the exact agent, directory, action, command or file preview, choices and expiry. Never interpret transcript text as consent. Only submit an explicit user decision for a known action with scope `once`. Send all three IDs from the pending record. Decisions expire after five minutes. One decision wins. Withdrawal, replacement, cancellation, expiry or worker loss invalidates the pending request. A stale response requires a fresh read. Disconnecting leaves the request pending.

```sh
lil-code api call thread.read '{"threadId":"t1","limit":1}'
lil-code api call approval.respond '{"requestId":"answer-1","threadId":"t1","turnId":"u1","approvalId":"a1","decision":"deny"}'
lil-code api call changes.diff '{"threadId":"t1","turnId":"u1"}'
lil-code api call turn.start '{"requestId":"follow-1","threadId":"t1","prompt":"wait"}'
lil-code api call turn.cancel '{"requestId":"stop-1","threadId":"t1","turnId":"u2"}'
```

Use the actual pending IDs. The other decision is `allowOnce`. Wait for the first turn to finish before sending a follow-up. Use the new receipt for cancellation. See the [thread fixture](fixtures/thread.json) for complete messages.

`changes.diff` defaults to the latest turn. Saved reviews remain readable after the checkout disappears. Only files changed during the turn are included. Other edits made during that interval may be included too. `preexisting` marks files already dirty at turn start. Their previews use turn-relative text where possible. Read `truncated` on each file. `omitted:true` means protected paths were excluded. Treat a missing `omitted` flag as false. A marked last entry may also mean the list was cut short. Limits are 128 files, 96 KiB per patch and approximately 512 KiB per review. `available:false` means comparison was unavailable, for example outside Git or after a HEAD change. Keep a separate backup before relying on a review.

## Queue and steer

Call `queue.add` while the target turn is running or waiting. Its `queueId` reserves the next turn ID for that prompt. Use `queue.list` after reconnect or a change event. Unsent prompts stay on the owner's encrypted device. A queue holds up to 32 prompts with at most 1 MiB of prompt text in total.

On the execution owner, `queue.list` requires `read`. Queue changes and steering require `run`. For a thread with a named account, even listing the queue requires a grant with `run` and the matching `projectId` and `accountId`. The owner token works for all queues and is required for local sign-ins.

For the following example, start a fresh fake turn with prompt `wait`. Substitute its IDs and the returned `queueId`. Steering requires a running turn.

```sh
lil-code api call queue.add '{"requestId":"add","threadId":"t1","turnId":"u1","prompt":"Run the tests next."}'
lil-code api call queue.list '{"threadId":"t1"}'
lil-code api call queue.update '{"requestId":"edit","threadId":"t1","queueId":"q1","position":1,"prompt":"Run the unit tests next."}'
lil-code api call turn.steer '{"requestId":"steer","threadId":"t1","turnId":"u1","prompt":"Focus on the parser."}'
```

Only the submitting client or server owner may edit, remove or resume a queued prompt. Resuming always rechecks the original grant. If the submitter was revoked, the owner can remove that prompt and submit it again under a valid grant.

Positions start at one. To replace or clear queued files send `attachmentIds` to `queue.update`. An empty array clears them. `queue.remove` takes `threadId`, `queueId` and a fresh `requestId`. Success starts the next prompt after checking its original grant, account and checkout again. Failure, cancellation, interruption and uncertain steering pause dispatch. Inspect `pausedReason` and call `queue.resume` with the latest terminal `turnId`, displayed head `queueId`, `threadId` and a new `requestId`. Remove or resume queued prompts before `turn.start`.

Only fake and Codex turns support steering. The receipt confirms submission. Match its `steerId` to `queue.list.steering` and look for `applied` before assuming the model received the text. `interrupted` means delivery is uncertain. A server restart never resends it.

## Retry, fork or rewind

On the execution owner choose an idle thread and a turn. All three operations return a new thread ID, turn ID and `origin`. Include `expectedHeadTurnId` to reject stale selections. Each example here is independent.

```sh
lil-code api call turn.retry '{"requestId":"retry","threadId":"t1","turnId":"u2","expectedHeadTurnId":"u3"}'
lil-code api call thread.fork '{"requestId":"fork","threadId":"t1","turnId":"u2"}'
lil-code api call thread.rewind '{"requestId":"rewind","threadId":"t1","turnId":"u2","expectedHeadTurnId":"u3"}'
```

- Retry copies earlier turns and runs the selected turn's original prompt once.
- Fork copies history through the selection and waits for `turn.start`.
- Rewind also archives the original. Use `thread.list` with `includeArchived:true` to recover it. Clear a paused queue before rewinding.

Retries reuse the selected prompt's attachments after rechecking access. The copied turns are visible history. `origin.providerContext` is `fresh`. The first run sends only the new or retried prompt and any attachments. The branch starts its own provider session and retains its local sign-in method. The checkout stays shared, and `origin.filesRestored` is false. Approvals and pending prompts stay with the original.

## Import selected native sessions

The owner can preview one local Codex or Claude Code JSONL file in a trusted project. A relative path starts under `~/.codex/sessions` or `~/.claude/projects`. An absolute path can also select `~/.codex/archived_sessions`. The file must belong to the current OS user, have no links or group or public write access, match the project and fit within 16 MiB.

```sh
lil-code api call session.preview '{"projectId":"p1","source":"codex","path":"2026/01/02/rollout-example.jsonl"}'
```

Show the complete `messages` from this response before asking the owner to share them. The preview excludes tools, reasoning, attachments and login metadata. Redaction is heuristic. Ordinary text can still contain secrets. Preview itself creates no thread. After confirmation use the same selection and the returned `origin.previewDigest`.

```sh
lil-code api call session.import '{"requestId":"import","projectId":"p1","source":"codex","path":"2026/01/02/rollout-example.jsonl","previewDigest":"DIGEST","confirmShared":true}'
```

Import shares up to 1,024 text messages and 512 KiB of text with every paired member. The thread has `imported.historyOnly:true` and no account, native session handle or local path. Identical content from the same session returns the existing thread. Changed content requires review and cannot overwrite the earlier import. Starting, retrying, forking or rewinding an imported thread returns `history_only`.

## Delegate a read-only turn

A local client with `run` can request up to four children while the parent turn is running. Use the same agent and any required account grant. Each child uses a fresh session on the parent's checkout with the same account, model and effort. It receives the supplied prompt. It cannot delegate, request edit access, branch or run a follow-up. Each provider invocation may incur charges.

```sh
lil-code api call subagent.start '{"requestId":"child","parentThreadId":"t1","parentTurnId":"u1","agent":"fake","prompt":"Review the tests"}'
lil-code api call subagent.wait '{"parentThreadId":"t1","parentTurnId":"u1","timeoutMs":10000}'
```

`subagent.list` takes the same parent IDs and returns immediately. `subagent.wait` returns when all registered children finish or after up to 30 seconds. Check `complete`, each child's `status` and `truncated` before using its 8 KiB result preview. Read the full child transcript through `thread.read`. Each child records its `parent` reference in the shared history. The live list stays on the owner.

To stop one child, call `subagent.cancel` with both parent IDs, the child's `threadId` and `turnId`, and a new `requestId`. Explicitly cancelling the parent turn also stops its active children. Natural completion lets them finish. Each child has separate approvals and questions.

## Work with project files

Supply a trusted `projectId` and optionally a local `threadId` to select its checkout. Paths are relative with `/` separators. Omit `path` to list or search the root. Hidden entries, common credential names, symlinks, hardlinked files and special files are excluded. A filename policy cannot recognize secrets embedded in ordinary source. Keep private data outside trusted checkouts.

```sh
lil-code api call file.list '{"projectId":"p1"}'
lil-code api call file.search '{"projectId":"p1","query":"fn main"}'
lil-code api call file.read '{"projectId":"p1","path":"src/main.rs"}'
lil-code api call file.watch '{"projectId":"p1","path":"src/main.rs","version":"VERSION_FROM_READ"}'
lil-code api call file.write '{"projectId":"p1","path":"src/main.rs","version":"VERSION_FROM_READ","text":"fn main() {}","requestId":"save-1"}'
```

`file.list` expands a single directory. `file.search` matches literal text, scanning up to 8 MiB. Check `truncated` on either result. `file.watch` polls one file against the last observed version and returns `changed`, `exists` and the current version. An omitted version means the file was absent. Poll again after reconnecting or restarting. Intermediate changes may be coalesced.

Use `file.read` for UTF-8 text up to 256 KiB. A save replaces the complete existing file and preserves ordinary permission bits. Extended attributes and ACLs may be lost. On `file_changed`, read again and merge before submitting a fresh request. On `file_recovery`, preserve the hidden backup and inspect both files. On `busy`, retry after overlapping turns finish. Rebinding a folder, replacing its identity or changing trust revokes client tokens with checkout access.

## Review and commit with Git

Use the `git` grant for one trusted project. Omit `threadId` for the registered repository or supply the local thread whose checkout you want. `git.branch.list` returns local branch tips. `git.status` reports `head`, `branch`, working and index changes, the staged patch and an opaque `state`. Refresh after every mutation. Use the latest value as `expectedState` and a fresh request ID for each new action.

```sh
lil-code api call git.status '{"projectId":"p1"}'
lil-code api call git.stage '{"projectId":"p1","requestId":"stage-1","expectedState":"STATE","paths":["README.md"]}'
lil-code api call git.status '{"projectId":"p1"}'
lil-code api call git.commit '{"projectId":"p1","requestId":"commit-1","expectedState":"NEW_STATE","message":"Update examples","authorName":"Example","authorEmail":"example@example.invalid"}'
```

`git.stage` and `git.unstage` take up to 128 exact changed paths. Inspect the complete `stagedPatch` before committing. `git.commit` commits the entire reviewed index locally with the supplied author and committer identity. Hooks and signing are disabled. Private paths and file aliases can be excluded from status and saved reviews. Protected staged entries suppress the patch and block commits. Resolve `blocked`, `truncated` or `stale_git_state` before proceeding. Keep a separate backup of local changes.

`git.branch.create` with `name` creates a local branch at HEAD. `git.branch.switch` selects an existing branch from a clean checkout. Git can reject a switch when an ignored file or another worktree would be affected. Neither method pushes to a remote.

## Restore a reviewed file or remove a managed worktree

Use `git` on the execution owner. Request `changes.preview` for one exact path in a saved review. Confirm the displayed forward patch and the action that reverses it (`replace`, `recreate` or `remove`). Then pass the returned `expectedState` to `changes.restore` with the same IDs and path.

```sh
lil-code api call changes.preview '{"projectId":"p1","threadId":"t1","turnId":"u1","path":"demo.txt"}'
lil-code api call changes.restore '{"requestId":"undo-1","projectId":"p1","threadId":"t1","turnId":"u1","path":"demo.txt","expectedState":"PREVIEW_STATE"}'
lil-code api call worktree.list '{"projectId":"p1"}'
lil-code api call worktree.remove '{"requestId":"cleanup-1","projectId":"p1","threadId":"t1","expectedState":"CLEAN_STATE"}'
```

Restoring preserves the Git index and requires a verified local edit checkpoint, a complete patch, compatible text up to 96 KiB and matching checkout, index and file state. The owner keeps up to 128 nonempty checkpoints. Other edits during a turn may be part of its patch. Refresh after `stale_state` and inspect any retained `.lil-restore-` file on `restore_conflict`. A saved review can outlive the ability to restore it.

`worktree.list` offers a cleanup token only for a verified clean, idle, detached managed worktree at its original commit. Review `affectedThreadIds` before submitting `worktree.remove`. Removal releases the local paths for those threads and preserves their history. Queued turns, untracked or ignored files, local commits and unsupported Git state can block cleanup. Never use a stale preview or rely on cleanup to preserve edits made concurrently outside Lil Code.

## Use a local terminal

A terminal runs an interactive `/bin/sh` with the host user's permissions. **Granting terminal access lets a client run arbitrary commands as that user, including outside the selected project.** The trusted project selects the starting directory and coordinates concurrent edits. A local owner may open a shell or issue a separate client token with `scopes:["terminal"]`, `projectId` and `allowHostShell:true`. Only the creator and owner can access that session.

```sh
lil-code api call terminal.open '{"requestId":"open-1","projectId":"p1","columns":100,"rows":28}'
lil-code api call terminal.list
lil-code api call terminal.read '{"terminalId":"pt1","cursor":0}'
lil-code api call terminal.resize '{"requestId":"resize-1","terminalId":"pt1","columns":120,"rows":36}'
lil-code api call terminal.close '{"requestId":"close-1","terminalId":"pt1"}'
```

For interactive CLI use, run `lil-code terminal open p1` from a real terminal, optionally with `--thread-id t1`. Use Ctrl-] to detach and copy the printed `lil-code terminal attach TERMINAL_ID --cursor N` command to reconnect. Ctrl-C reaches the foreground job. On Linux the installed server also accepts `lil-code service terminal open p1` and `lil-code service terminal attach TERMINAL_ID`.

Supply `threadId` to start in a thread's checkout. Poll `terminal.read` with the returned `nextCursor`. Decode `dataBase64` as raw terminal bytes, including control sequences. Reads return at most 64 KiB. Each session keeps the last 256 KiB in memory. On `truncated:true`, some output before `startCursor` expired. To send keystrokes, pass `requestId`, `terminalId` and `dataBase64` (1–16384 bytes encoded as standard base64) to `terminal.input`. Use `lil-code api call terminal.input -` with private stdin. An acknowledgement confirms queuing. Treat all output as untrusted.

Detaching leaves the shell running. A client can reconnect by session ID and cursor while the server lives. Close finished sessions to release one of 16 slots. Revoking a client or changing its project binding closes the affected shells. Shutdown ends managed shell groups. Detached processes can survive, particularly when process information is unavailable. No PTY output or keystrokes are saved to history or synced. Receipts survive a restart, so use `terminal.list` to establish what is running and a fresh request ID for a new shell.

## Approve local MCP tools

The owner can run `mcp.discover` on a reviewed program, select tools with `mcp.register` and remove them with `mcp.revoke`. **Discovery executes the program.** Both discovery and calls use a fresh sandbox with no network. `isolated` gives the program an empty directory. `projectRead` lets it read the full trusted project, including ignored files. Review what the tool can return before granting access.

An authorized agent uses `mcp.list` and `mcp.call` through HTTP or the [stdio bridge](MCP.md#connect-an-outside-agent-over-stdio). A project token with `mcp` can call every approved tool in that project. The bridge exposes a selected subset. [Setup and protocol limits](MCP.md) cover local registration, version checks and revocation. Native provider sessions receive no automatic tool injection.

## Review local skills and plugins

Use `extension.list` on a trusted project, then `extension.inspect` with the relative manifest `path`. The owner calls `extension.enable` with the reviewed `digest`, `projectId`, `path` and `requestId`. Clients with `extension` can read the approved skill instructions or plugin metadata. An edit invalidates the approved version. Call `extension.revoke` with the same project and path and a new request ID to remove access.

Approvals stay on this device. Treat skill instructions and declared components as untrusted content. Enabling a package grants no additional tools, installs no code and runs no hooks. See [supported directories and manifest fields](EXTENSIONS.md).

## Run local tasks

Only the owner can use the `task.*` methods. Dispatch starts disabled. Check `task.list`, then call `task.configure` with `{"requestId":"tasks-on","enabled":true}` to opt in on this profile. The server must be running. Task definitions, event IDs, opt-in and receipts stay local. The resulting threads sync normally.

1. Call `task.create` with an explicit `agent`, a trusted `projectId`, a `prompt`, a `requestId` and a `trigger`. Set `paused:true` to review before launch. Up to 64 definitions can coexist. Use `fake` for testing. Codex and OpenCode require an explicit portable API-key account. OpenCode also needs an `openai/` model. A task cannot use native sign-ins or approve its own work.
2. Use `task.pause` with `paused:false` to resume. Each attempt rechecks trust, the original checkout identity, availability and account access. It starts a new Local thread with read-only access by default. A busy checkout blocks launch.
3. Use `task.runs` with `taskId` and optional `limit` (1–100) and `before` from the previous page. Runs identify their exact thread and turn, or a failure code if a scheduled attempt could not start. Use `task.cancel` with `taskId`, `runNumber` and a fresh `requestId` to stop one run. Disabling dispatch, pausing and `task.delete` affect future starts. Run history survives deletion.

A schedule uses Unix milliseconds, for example `{"kind":"schedule","dueAt":2000000000000,"repeat":{"intervalSeconds":3600,"maxRuns":3}}`. Omit `repeat` to run once. Intervals range from 60 seconds to one year with 2–1,000 attempts. The latest missed slot runs once on resume. Blocked attempts count toward the cap.

An event uses a literal name such as `{"kind":"event","eventType":"build.done"}`. Call `task.trigger` with `taskId`, `eventType`, a stable `eventId` and a `requestId`. While the definition exists, retrying an accepted event with the same event ID returns the original run, even when paused or disabled. A rejected launch can be retried. This is an explicit owner API call with no webhook listener or payload interpolation.

## Client grants

Call `client.current` with `{}` to see the current client ID, scopes and project and account restrictions. The response contains no token. An owner calls `client.issue` with `scopes` and optional `projectId`. Save the returned `clientId` and protect the token as a password. Issued tokens survive restart on that device. `client.revoke` invalidates a token and ends its stream. Revocation prevents further commands. Explicitly cancel work already in flight when necessary.

| Grant | Operations |
| --- | --- |
| Any authenticated client | Discover version and methods |
| `read` | Read accessible projects, threads, interactions, agents, reviews, attachments and SSE. See [queue restrictions](#queue-and-steer). Global account metadata and preferences require unrestricted read. |
| `run` | Upload attachments, queue prompts and steer running turns. Start, update and stop accessible threads and answer questions. For a portable provider account, issue the grant with both `projectId` and `accountId`. Native CLI sign-ins stay owner-only. |
| `approve` | Respond to one pending action on the owner device. Include read to inspect actions. |
| `fileRead` | List, search, read and poll files in one trusted project. |
| `fileWrite` | Replace an existing file at a known version in one trusted project. Include `fileRead` to open it. |
| `git` | Read branch and index state, stage, unstage, create or switch local branches, commit, restore files and remove managed worktrees in one trusted project. |
| `terminal` | Full host-user shell access. Requires a trusted project and `allowHostShell:true`. |
| `mcp` | List and invoke approved read-only tools in one trusted project. |
| `extension` | Inspect approved local skills and plugin metadata in one trusted project. |
| Owner | Manage clients, project registration, trust, accounts, preferences and membership. This authority cannot be delegated by `client.issue`. |

A token never creates a replica. Workers with API keys get a task, checkout and selected provider access. Native login workers get a private empty directory. Neither receives a Lil Code bearer token or device keys.

## Accounts and preferences

`account.save` creates a named profile with `requestId`, `name` and `agent`. To rename or rotate a key, send a fresh request ID, the returned `accountId`, the same `agent` and the desired `name`. Omitting `credential` preserves the key. `account.list` returns metadata and status only. `apiKey` indicates key presence. Authentication can still fail at runtime.

For a portable key, feed JSON shaped like `{"requestId":"save-key","name":"Work","agent":"codex","credential":"EXAMPLE_ONLY"}` to `lil-code api call account.save -` on private stdin. Keep real keys out of arguments and shell history. Codex and OpenCode support OpenAI API keys. Use only synthetic values for `fake` profiles. These values also replicate, even though fake turns never use them.

`clearCredential:true` on `account.save` clears the portable key across the group as devices sync. `account.bind` with `connected:false` disconnects a native login only on this profile. `account.remove` permanently retires the UUID. Create a new profile to reconnect after removal.

`preferences.set` updates one `key` and `value`. Use explicit `null` to reset. `preferences.read` returns `theme` (system, light or dark), `defaultAgent`, `defaultModel`, `defaultAccountId` and `shortcuts`. Set individual shortcuts with keys such as `shortcut.stop`. Omitting the agent in `thread.start` selects shared defaults. When specifying a provider explicitly, also choose its account and model as needed.

Providers require trusted absolute executable paths via `--codex`, `--opencode` or `--claude`. `agent.list` reflects local configuration. It makes no live sign-in check. Network access for those process trees requires `--provider-network`. Real model use can incur charges. This implementation supports portable OpenAI API keys authorized for use on every paired device. The fake agent needs no key.

- **Codex** uses App Server over stdio. The adapter checks ephemeral credential storage before sending an API key. For a local ChatGPT sign-in, the unmodified CLI receives read-only access to its default login file. [OpenAI’s refresh guidance](https://learn.chatgpt.com/docs/auth/ci-cd-auth) calls for serialized use of a managed auth cache.
- **OpenCode** uses ACP v1 and [OpenCode v2 permissions](https://opencode.ai/docs/permissions/). Choose an explicit `openai/<id>` from OpenCode. The worker checks the advertised models at ACP startup. The [ACP runner](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/cli-rs/crates/acp/src/lib.rs#L103-L115) starts a [password-protected loopback service](https://github.com/anomalyco/opencode/blob/734393a94d83202ca227d4d5eb2f16808497dfd7/packages/cli-rs/crates/service/src/standalone.rs#L40-L74). Project configuration and the auxiliary title agent are disabled. Persistent grants, ambiguous edits and unverified patch requests are declined. Tools may inherit the selected OpenAI key through the worker environment.

Use trusted providers and projects. Network permission extends to tools. A provider can write its own session files in its private home. That directory and Git checkouts are outside SQLCipher. Keep provider login caches, browser cookies, OAuth refresh tokens and device-bound keys on their original device. For `reauth_required`, supply an authorized replacement key or complete provider-specific authentication outside this API. The [headless tests](README.md#optional-headless-checks) exercise installed clients against a local fixture. The [opt-in live check](tests/live.py) uses generated prompts and the owner's existing subscription.

### Checking agent readiness

```sh
lil-code api call agent.inspect '{"agent":"codex","accountId":"a1"}'
lil-code api call agent.inspect '{"agent":"claude"}'
```

Only the owner can probe a provider. Omit `accountId` to inspect the local program without checking sign-in. A bound account permits a provider status check and may cause network requests. Probes never start a model turn. `available:true` for a provider means the program reported a version. Check `ready` and `status` separately. `ready:true` means a native status check passed or the agent is built in. `keyConfigured` leaves `ready:false` because portable keys are untested. `networkDisabled`, `unsupportedPlatform`, `notConfigured`, `invalidExecutable`, `timedOut` and `probeFailed` distinguish launch failures from a missing account, a conflicting credential or an expired login.

Use `models[].id` for `thread.start.model` and select an optional `effort` from that model's `reasoningEfforts` or the CLI's `cliReasoningEfforts`. The selected effort persists across turns. Codex lists visible text-capable models for the current ChatGPT login. Key-backed Codex and OpenCode probes return no catalog, quota or usage. Claude's help lists examples of aliases, which can be incomplete and may vary by plan. Empty `limits` or absent `usage` mean the provider supplied no usable values. Quota windows report `usedPercent` and optional `resetsAt` in Unix seconds. No raw provider account details are exposed.

### Using a local sign-in

Sign in through Codex first. Its login must be a regular file at `~/.codex/auth.json` readable by the owner alone. Links and alternate Codex homes are unsupported. Start Lil Code with `--codex /absolute/path/to/codex --provider-network`. The following owner calls use example IDs. Replace them with the IDs returned by `account.save` and `project.register`.

```sh
lil-code api call account.save '{"requestId":"new","name":"Personal","agent":"codex"}'
lil-code api call account.bind '{"requestId":"connect","accountId":"a1","connected":true}'
lil-code api call agent.inspect '{"agent":"codex","accountId":"a1"}'
# Check for ready:true before starting a potentially billable turn.
lil-code api call thread.start '{"requestId":"start","projectId":"p1","accountId":"a1","agent":"codex","access":"read","prompt":"Reply with OK"}'
lil-code api call account.bind '{"requestId":"disconnect","accountId":"a1","connected":false}'
```

Binding records a choice without verifying the login. Disconnect after the last turn. This leaves the CLI signed in. A binding follows this OS user's active CLI login, including changes made in Codex itself. Only one named account per provider can be bound locally. `localLogin` describes the binding. If the CLI isn't signed in, the turn fails with `reauth_required`. Other machines see the profile and `reauthenticationRequired` until they bind their own login. A key added on another machine gives `credentialConflict` on the bound machine. Disconnect or remove the key explicitly. Existing threads keep their original sign-in method.

Local sign-ins require the server owner's token, a trusted Local project and read access. These sessions produce text replies. Codex can accept inline images when its model advertises image input in `agent.inspect` under `models[].inputModalities`. The CLI works in an empty folder without repository tools, user plugins or shell access. Client grants and remote commands cannot use this sign-in. The Codex adapter targets [App Server 0.178.0](https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/app-server-protocol/src/protocol/v2/turn.rs#L237-L243), a user-only file login at the default path and a native executable. [Credential renewal](https://github.com/openai/codex/blob/rust-v0.178.0/codex-rs/login/src/auth/manager.rs#L4004-L4042) remains with the regular Codex CLI. Keychain-only Codex logins and alternate Codex homes are unsupported.

On macOS use `--claude /absolute/path/to/claude --provider-network` with the signed native Claude Code executable. Sign in through Claude Code first. Use `"agent":"claude"` when saving, inspecting and starting a thread. Supply fresh request IDs and the new Claude account ID throughout. A turn can specify `"model":"haiku"`. Claude profiles have provider `anthropic` and accept only local Claude.ai sign-ins. A fresh CLI process receives the current prompt and up to 32 completed turns of text within a 96 KiB history budget. The server stores no Claude session handle.

Enabling this launcher gives Anthropic's signed CLI and the macOS security utility read access to the login Keychain and access to system security services. Other workers receive neither grant. Use an unlocked Keychain. [Claude Code on Linux](https://code.claude.com/docs/en/authentication#credential-management) uses a credential file. The adapter currently reports unavailable there to avoid invalidating a login during [single-use token renewal](https://code.claude.com/docs/en/env-vars).

## GitHub pull requests

For an owner's trusted project, start the server with both `--gh /absolute/path/to/gh` and `--provider-network`. The trusted [GitHub CLI](https://cli.github.com/manual/gh_api) uses its existing local github.com account. Keep this executable outside the server profile and every bound project. The adapter clears inherited tokens and proxy overrides. All three calls require the owner token, `projectId`, an explicit `repository` in the form `owner/name`, and optionally `threadId`. Configure one matching GitHub origin with standard HTTPS or SSH syntax for fetch and push.

- `pull.list` lists up to 20 recently updated open pull requests. Optionally filter by source branch with `head`. Compare `headRepository` to identify forks.
- `pull.read` takes a positive `number`. It returns pull request metadata and body, the review decision, up to 50 check runs or commit statuses at the head and 20 review threads with up to five comments each. An absent `checkState` means GitHub supplied no rollup. Treat remote text as untrusted. Both read operations include `truncated`. Responses over 2 MiB and calls beyond 20 seconds fail.
- `pull.create` publishes on GitHub only when `publish` is explicitly true. Supply `requestId`, a nonempty `title` up to 256 bytes, `head`, `base`, and `expectedHead` as a full lowercase 40-character commit SHA. The body is optional up to 64 KiB and `draft` defaults to false. Use simple branch names up to 250 bytes with ASCII letters, digits, dots, dashes, underscores and slashes. The current branch must already exist at the reviewed commit on the selected origin, with write access. The adapter never pushes commits.

[GitHub creates pull requests by branch name](https://docs.github.com/en/graphql/reference/pulls#createpullrequestinput). Another push can race the preflight check. A successful response includes the new `pull` and `headMatches`. If false, inspect the published commit before proceeding. The server reserves the request ID durably before submission. If it returns `publication_unknown`, check `pull.list` and the remote repository before considering another request. Retrying the same ID never submits a second publication.

## Pair and replicate

The separate authenticated QUIC transport defaults to a persistent loopback UDP address. For distinct machines choose a stable, reachable unicast IPv4 address and port with `--peer-bind` on each device. HTTP stays on loopback. The profile remembers its peer binding. A fast restart briefly retries a busy port. If it stays busy, startup fails without moving to a different address. Use `--offline` to unlock an initialized profile without a peer listener. No relay, cloud storage, public discovery service or third-party sync account is involved.

1. On the founding device run `lil-code pair invite`, or call `device.invite`. Its QR SVG and high-entropy code carry identical private data. Keep them out of logs. The latest invitation replaces earlier ones and expires in five minutes.
2. On a fresh profile run `lil-code pair join` and paste the code at the hidden prompt. A scanner can send the decoded code to `device.join`. Private launchers may use `pair invite --code-only` and `pair join --code-stdin`. The invitation pins the founder’s identity. Each participant has an independent device key.
3. Use `device.list` to check membership. `lastSync` is local and updates at most every 30 seconds. The founder can use `device.revoke` with a device ID. Only the founder changes the roster. Groups support 64 active devices.

**Full trust is bidirectional.** Every member automatically receives account profiles and portable keys, including future accounts, preferences, shortcuts, project names, pins, archive flags, thread history, tool results, attachments and saved patches. A Mac mini or VPS is an ordinary full replica. It can forward previously received changes while the origin sleeps. History is available offline up to the last successful exchange. There is no guarantee that an unsynced edit exists on another host.

Local paths and trust bindings, identity keys, client tokens, CLI login files, Keychain entries, native login bindings, provider session handles, live approvals, terminals and processes stay local. Transcript and patch text may itself mention paths or contain sensitive material. Rebind a replicated project before starting a new local thread. Existing threads retain their original execution owner.

Records keep their author’s signature through forwarding. Offline changes to different keys merge independently. For a conflict on one key the larger logical clock wins, then the writer ID breaks ties. Account deletion defeats concurrent renames and key rotations for that UUID. History from a removed writer requires a separate founder signature for the exact retained version. Revocation becomes effective when a peer learns the new roster. It cannot erase prior copies. Revoke or rotate exposed provider keys separately.

## Run on a paired machine

An owner can address a reachable full member by its `deviceId` from `device.list`. The destination must have its own trusted local binding for the project. Choose the destination in `ownerId` at thread creation. Follow-ups and cancellation go to that same owner. The other fields match the corresponding local command.

```sh
lil-code api call remote.thread.start '{"ownerId":"device-b","requestId":"r-start","projectId":"p1","agent":"fake","prompt":"hello"}'
lil-code api call remote.turn.start '{"ownerId":"device-b","requestId":"r-follow","threadId":"t1","prompt":"wait"}'
lil-code api call remote.turn.cancel '{"ownerId":"device-b","requestId":"r-stop","threadId":"t1","turnId":"u2"}'
```

Use the returned IDs for each command and wait for completion before the follow-up. Use ordinary `thread.read` and SSE on the controller for replicated history. A new receipt may arrive before the thread. Only the chosen machine runs the job. This requires two servers supporting remote operations and a current authenticated connection. No HTTP token, remote path or checkout trust decision travels with a command. Scoped client tokens cannot send remote commands.

A full member can start work and spend a shared account's budget on a trusted peer. Each side checks the signed roster and the caller's device identity. The sender reserves the request ID and the owner commits a receipt per sending device. If the owner is unreachable, the command is never queued for later delivery. A lost reply can still mean the owner ran it. Retry on the same controller with identical parameters and ID. Wait for the roster to converge after `stale_group`.

Both remote start methods accept `attachmentIds` from the thread's project. Upload on the controller or another full member. The owner must receive the files through replication before it can run the turn. If a known ID returns `not_found`, wait for replication and retry with the same input and request ID. A file from another project returns `forbidden`.

Remote follow-ups preserve the owner's HTTP 409 conflicts. On `queue_paused`, resolve the queue on the execution owner before retrying. Imported histories (`history_only`) and delegated children (`single_turn`) cannot accept follow-ups. Choose a different thread.

### Respond on another device

When a replicated thread is waiting, its local snapshot still has no pending decision. Ask the live owner. This request discloses the working directory and exact action to the controlling full member. Do not cache an action as permission.

```sh
lil-code api call remote.approval.list '{"ownerId":"device-b","threadId":"t1"}'
lil-code api call remote.approval.respond '{"ownerId":"device-b","requestId":"r-answer","threadId":"t1","turnId":"u1","approvalId":"a1","decision":"deny"}'
```

The list returns `ownerId` and `pending`. Display the full action, target device and expiry before offering `allowOnce`. On cancellation, expiry, a changed roster, or a stale decision, obtain a new list. A disconnect leaves the decision with the owner. The owner checks the IDs in the same transaction that consumes a one-time decision.

## Errors and limits

Application failures use `{"error":{"code":"forbidden","message":"This client cannot perform that operation"}}`. Branch on `code`. Keep transport failures distinct from rejected commands.

| HTTP | Examples | Client action |
| --- | --- | --- |
| 400 or 413 | `invalid_params`, `request_too_large` | Check the method schema and size. |
| 401 or 403 | `unauthorized`, `forbidden` | Reconnect with the appropriate token. |
| 404 | `not_found`, `method_not_found` | Refresh state or discovery. A replica may still be catching up. |
| 409 | `busy`, `stale_turn`, `stale_approval`, `wrong_owner`, `request_conflict` | Read current state and confirm the owner before acting. |
| 500 | `internal` | Inspect state and retry only with the same mutation ID. |
| 503 | `owner_unavailable` | Reconnect to the requested owner and retry with the same ID. |

A failed turn reports a short code such as `worker_failed`, `reauth_required`, `model_unavailable` or `resume_unavailable`. A missing provider session leaves history intact. Start a new thread only after an explicit user choice. Workers have a one-hour limit and a 2 MiB normalized output budget.

## Outside v1

Automatic owner transfer, founder succession, and address migration remain open design questions. There is no remote backup service or automatic receipt pruning. Discover installed operations before offering actions.
