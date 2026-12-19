import { Cable } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const compatibility: Guide = {
  path: '/compatibility',
  title: 'API compatibility',
  group: 'Developers',
  icon: Cable,
  lead: 'Two builds can speak HTTP v1 and still offer different actions. Here’s how to keep a conversation going when either the client or the server is newer.',
  sections: [
    {
      id: 'guarantees',
      title: 'What v1 guarantees',
      blocks: [
        '**HTTP v1.** Use `POST /v1/<method>` with JSON. The server checks authorization on every call. When it supports server-sent events (SSE), [refresh snapshots](/protocol#events) on `ready` and `changed`. For a recorded write, an authorized [exact retry](/compatibility#retry) with the same profile and client identity returns the saved receipt.',
        '**What to check.** Discover capabilities, methods, input fields and your grant. A v1 match alone gives you no particular permission or agent feature.',
        '**Scope.** The v1 policy covers basic conversations. It doesn’t guarantee that every past and future release will work together or that an older server can open a [newer profile](/server-lifecycle#profile).',
      ],
    },
    {
      id: 'versions',
      title: 'When versions differ',
      blocks: [
        'We tested two v1 builds with 27 and 97 methods, each taking a turn as the server. Both clients discovered methods, listed projects and threads, started and read a thread, checked progress, declined an approval, sent a follow-up and cancelled the running turn.',
        {
          caption: 'How a client should handle different versions',
          columns: ['Situation', 'Client behavior'],
          rows: [
            ['Newer client', 'Use the older server’s available methods. If steering is missing, let the turn finish and offer a follow-up. Keep unsent edits.'],
            ['Older client', 'Read the fields you understand. Show unfamiliar states as unknown and pause actions that depend on them.'],
            ['Different API major', 'Pause live commands. Mark cached history as stale, preserve drafts and explain which side needs a compatible build.'],
          ],
        },
      ],
    },
    {
      id: 'discovery',
      title: 'Check support for steering',
      blocks: [
        '[Steering](/turns#queue-and-steer) adds instructions to a running turn. Use a [connected CLI](/server#connect) to inspect the server without changing the turn.',
        shell('lil-code api call server.hello', 'lil-code api list --json'),
        'Check that `server.hello` reports `version` 1 and the expected `deviceId`. Look for `turnSteer` in `capabilities`. If the method list includes `turn.steer`, inspect its schema.',
        shell('lil-code api describe turn.steer --json'),
        'Expect a mutation with the `run` grant. Check `inputSchema` for `threadId`, `turnId`, `prompt` and `requestId`. If the catalog also lists `client.current`, check your own access.',
        shell('lil-code api call client.current'),
        'Check your [grant](/access#client-grants), project and account restrictions. The server still checks the turn. Today it must be running with Codex or the test agent.',
        'Some older servers omit `client.current`. Treat permissions as unknown. Use reads the server allows and confirm permission separately before offering privileged actions. Never assume owner access.',
      ],
    },
    {
      id: 'offline',
      title: 'Offline exports and OpenAPI',
      blocks: [
        'When building a client, use the installed CLI to write an OpenAPI 3.1 document to standard output. You can redirect it to a new JSON file for your code generator.',
        shell('lil-code api openapi'),
        'The document describes one POST per method, `GET /v1/events`, bearer authentication, grants and errors. For example, `turn.start` has operation ID `turnStart` and schemas `TurnStartInput` and `TurnStartResult`.',
        'For the native discovery format used by the [API reference](/api), export the version, method list and matching descriptions.',
        shell('lil-code api export'),
        'Both commands read the installed binary’s registry without a running server, profile or credentials. Your server may run a different build. [Check it at connection time](/compatibility#discovery) before enabling an action.',
      ],
    },
    {
      id: 'fields',
      title: 'Requests and responses',
      blocks: [
        '**Requests.** Send only supported fields. An older server rejected even `"attachmentIds": []` and `"effort": null` on `thread.start`. Omit unsupported options the user didn’t select. If they chose a model, attachment or effort the server cannot honor, keep the draft and explain what needs to change.',
        '**Responses.** Ignore extra fields while validating the values you need. In a test, a strict older reader rejected a forked thread because it had a new `origin` field. The same build’s generic JSON client could read the thread.',
        '**Unknown status.** Preserve the original value and show it as unknown. Never infer completion or permission. If a pending action or its choices are unfamiliar, leave it unanswered and refresh the thread.',
      ],
    },
    {
      id: 'retry',
      title: 'Recover a missing reply',
      blocks: [
        'Before sending a write, save the method, serialized JSON body and `requestId` privately. The write can succeed even if the connection drops or your client can’t decode an HTTP 200 reply. If the outcome is unclear, check the affected state first. For a new turn, read `thread.list` or `thread.read`.',
        'For a genuine retry, use the same server profile, client identity, method, body and request ID. An exact retry of a recorded `thread.start` returns its original receipt. A fresh ID could start another thread.',
        'For example, a server accepted `"effort": null` and returned the same receipt on retry. Rebuilding the JSON without that field changed the input. Reusing the ID then returned HTTP 409 `request_conflict`. Only one turn existed.',
        'For changes outside the database, inspect the actual state. A result such as `git_uncertain` means the change might already have happened. Check the checkout and index before deciding what to do. See [receipts and retries](/protocol#receipts).',
      ],
    },
    {
      id: 'reconnect',
      title: 'Refresh after reconnecting',
      blocks: [
        'On a disconnect, mark the view stale. Recheck the server, methods and permissions when you reconnect or change credentials. Keep cached results separate for each server, account and grant.',
        'With `sse` and `read` access, subscribe to [events](/protocol#events) before loading snapshots. On every `ready`, refresh projects, threads and the open conversation. On `changed`, reread affected state. If a change arrives during a read, refresh again.',
        'Without SSE, offer a manual refresh using the reads you’re allowed to make. Reconnecting never requires resending a prompt.',
      ],
    },
    {
      id: 'device-and-profile-versions',
      title: 'Device and profile versions',
      blocks: [
        'The [HTTP API](/protocol) connects a client to its local server. [Paired devices](/pairing#run-on-a-paired-machine) use a separate protocol, `lil-code/device/1`. An incompatible peer cannot establish that connection. Local work remains available. Remote commands require a live owner and never queue for an offline peer.',
        'The [profile format](/server-lifecycle#profile) also has its own version. HTTP compatibility doesn’t imply a database can be upgraded or rolled back. Device identity keys, checkout paths and request receipts stay on their own machines.',
      ],
    },
  ],
}
