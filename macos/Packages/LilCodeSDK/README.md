# LilCodeSDK

This Swift package builds separately from the Mac apps. Apple Swift OpenAPI
Generator creates the internal client and wire types at build time. The public
`LilCodeAPI` takes a URL and a caller-supplied transport or a numeric HTTP
loopback URL and scoped bearer token. The loopback transport disables redirects,
cookies, shared credentials and automatic authentication retries. The host
owns discovery, credentials and service lifetime. Pixelbook stays offline.

## Test the checked-in snapshot

Run `swift test --force-resolved-versions` here. Once SwiftPM has downloaded
the pinned dependencies, generation uses only the checked-in files. The tests
use a recording transport with synthetic JSON for every POST and an in-memory
event stream for `GET /v1/events`. Every operation also rejects an extra
request field and accepts a new response field. Separate fixtures exercise
all populated nullable references that minimal examples would omit.
Socket fixtures also exercise actual loopback HTTP, fragmented events,
cancellation, authentication challenges, lost replies and explicit retries.

## Check a new export

Use a trusted offline export of the server registry. These commands assume
`lil-code` is already on your path. The check itself needs only the resulting
file, Python 3.9 or later and Swift.

```sh
mkdir -p .build
lil-code api openapi > .build/api.json
Scripts/check .build/api.json
```

The check compares the Swift projection, schema fingerprint and typed test
cases, then runs the suite with the export’s actual request examples in memory.
To adopt an intentional change, review the server contract first, run
`python3 Scripts/project.py .build/api.json --write`, review the two generated
files and run the check again. When methods change, update the expected count
in `OperationTests`. Keep raw exports and generated Swift client code out of Git.

## Public operations

`hello()` returns identity, major version, capabilities and request size.
`readThread(id:before:limit:)` returns a summary with opaque string IDs, a
full-width cursor and the original status. Check `knownStatus` before making
decisions. Unknown values do not imply that work is finished.

Check `currentClient()` and `listMethods()` together. Subscribe to `events()`
before loading projects, threads and selected transcripts. A ready event or
reconnect requires fresh reads. A changed event invalidates cached data.
V1 events have no history cursor. Use `readTranscript(id:before:limit:)` for
history pages. Review the complete current action and allowed choices before
preparing an approval, and keep the server's thread and turn IDs for Stop
and saved changes. Unavailable or truncated reviews are explicitly marked.

For the conversation sidebar, pair `listThreads(includeArchived: true)` with
`readSidebar()` on a full-profile reader. Restricted readers can list only
their own threads. Resolve archived conversations first, then ordered pins,
then section membership and finally grouping. Refetch both lists on change.
Use a separate client with `read` and `organize` for `prepareSectionCreate`
and `prepareSidebarChange`. Retry the original prepared mutation only while
the outcome is uncertain. An invalidated insertion target requires a refresh.

Before writing, check that `hello()` advertises `conversationAccess` and verify
the current client's grants. The host manages saved accounts. Each account
determines the provider and billing method. A local subscription start requires
the host's separate, verified owner channel. Never retry a rejected scoped call
with that authority.

Start a conversation with `prepareThreadStart(accountID:prompt:)`. A project is
optional and selecting one grants no file access. In a trusted project the user
can choose `.read` to read files or `.edit` to request approval for edits and
commands. Keep the default `.none` on every new conversation until they choose.

For each follow-up, call
`prepareTurnStart(threadID:prompt:access:expectedHeadTurnID:)` with the user's
current choice and the last turn ID they saw. This prevents an older window
from silently inheriting or changing another window's permissions. After a stale
turn error, refresh the transcript and let the user review before sending again.
`ThreadRecord.access` gives the current permission. `Turn.access` records the
permission used for that specific turn.

The typed start, follow-up, cancel and approval helpers generate a request ID
unless the caller is restoring an existing attempt. They freeze the input
before the first send.

Use `prepareThreadStart(json:)` with the original UTF-8 input. It validates
the input and binds it to this client. The resulting value distinguishes
omitted, null and explicit effort. Its `send()` method makes one attempt.
If a reply is lost, reconcile the outcome first. For a genuine retry under
the same authorization, reuse the same prepared value. It transmits the
original bytes and request ID on every attempt. A new prompt or option
requires a new request ID. Keep prepared values in memory and out of logs.

A server failure includes the HTTP status and any decoded code and message.
Treat unfamiliar codes conservatively. Neither a lost reply nor a conflict
triggers an automatic retry.

## Swift adaptations

[project.py](Scripts/project.py) walks the request and response references
separately. It keeps closed inputs strict and opens response objects and
string enums to additions. Object discriminators still select a single known
shape. Optional references can decode null as nil. The
[generator configuration](Sources/LilCodeSDK/openapi-generator-config.yaml)
maps unsigned aliases to Swift integers of the declared widths. These changes
apply only to the generated Swift client. The server export remains authoritative.
