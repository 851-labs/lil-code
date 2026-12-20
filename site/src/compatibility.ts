import { Cable } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const compatibility: Guide = {
  path: '/compatibility',
  title: 'API compatibility',
  group: 'Developers',
  icon: Cable,
  lead: 'Lil Code is in early development. The API and database schema can change between builds, even when both servers report HTTP v1.',
  sections: [
    {
      id: 'guarantees',
      title: 'Use matching builds',
      blocks: [
        'Use the [Mac preview](/mac-preview#install) with its bundled server. For [Lil Code Dev](/mac-dev#build), build the app and helper from the same checkout. For an independent client, generate or check its types against the server you intend to run.',
        'There’s no guarantee of backward compatibility or database migration. Test each development revision with a [fresh, disposable profile](/server#profile). Keep your everyday data with the build that created it.',
        'The current [HTTP API](/protocol) accepts JSON at `POST /v1/<method>`. Check each method’s schema, your grant and the server’s capabilities before using it. The server authorizes each request.',
      ],
    },
    {
      id: 'versions',
      title: 'When versions differ',
      blocks: [
        'Keep the draft and pause the affected action. A matching version number alone can’t tell you whether a request will have the intended effect.',
        {
          caption: 'How a client should handle different versions',
          columns: ['What changed', 'What to do'],
          rows: [
            ['Client or server', 'Reconnect and inspect the live methods. If their behavior differs, use matching builds before sending.'],
            ['A required field or permission', 'Explain what is missing. Never drop an access choice or switch accounts to make a request succeed.'],
            ['Profile format', 'Keep the original profile with its build. Start the development server with a fresh profile.'],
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
        'If you can’t confirm a required permission, leave that action disabled. Never assume owner access.',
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
        '**Requests.** Send only fields in the current input schema. Omitted, empty and null values can have different meanings. Check the account, project and requested access before sending.',
        '**Responses.** Validate the fields you use. Ignore extra fields you don’t need. If a required value is missing, stop and refresh.',
        '**Unknown status.** Preserve the original value and show it as unknown. Never infer completion or permission. If a pending action or its choices are unfamiliar, leave it unanswered and refresh the thread.',
      ],
    },
    {
      id: 'retry',
      title: 'Recover a missing reply',
      blocks: [
        'Before sending a write, save the method, serialized JSON body and `requestId` privately. The write can succeed even if the connection drops or your client can’t decode an HTTP 200 reply. If the outcome is unclear, check the affected state first. For a new turn, read `thread.list` or `thread.read`.',
        'For a genuine retry, use the same server profile, client identity, method, body and request ID. An exact retry of a recorded `thread.start` returns its original receipt. A fresh ID could start another thread.',
        'Don’t rebuild a retry from the composer’s current settings. Changing the input for a recorded request ID returns HTTP 409 `request_conflict`. To change access, first resolve the original request, then send a separate turn with a fresh ID.',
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
        'The [profile format](/server-lifecycle#profile) has its own version. The current development server and preview build 8 each refuse the other’s profile. Device identity keys, checkout paths and request receipts stay on their own machines.',
      ],
    },
  ],
}
