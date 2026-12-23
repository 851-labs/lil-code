import { Radio } from 'lucide-react'
import { examples, shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const protocol: Guide = {
  path: '/protocol',
  title: 'HTTP and SSE',
  group: 'Developers',
  badge: 'Development build',
  icon: Radio,
  lead: 'The development server uses HTTP v1. Send JSON to call a method and use server-sent events to learn when to read fresh state. Methods and fields can change between builds.',
  sections: [
    {
      id: 'connect',
      title: 'Connect to the local server',
      blocks: [
        'Start a [foreground server](/server) or [Linux user service](/linux). For a native client, use the loopback URL and a [scoped token](/access). Omit `Origin`. The server rejects browser-origin requests. Disable redirects and proxies to keep credentials local.',
        'Send a JSON object to `POST /v1/<method>` with `Content-Type: application/json` and `Authorization: Bearer <token>`. The response body is the result object. Send the same authorization header on the event stream.',
        'Start with `server.hello` and `{}`. Check `version` is 1 and inspect `deviceId`, `capabilities` and `maxRequestBytes`. If the server reports a major version you don’t support, pause live commands. See [API compatibility](/compatibility) for checks within v1.',
        shell('lil-code api call server.hello', 'lil-code api list --json', 'lil-code api describe turn.start --json'),
      ],
    },
    {
      id: 'describe',
      title: 'Inspect a method',
      blocks: [
        '`api.list` returns method names, summaries, required grants and mutation flags. Use `client.current` to [check your own grant](/compatibility#discovery). The [API reference](/api) is a snapshot. Use `api.describe` against the running server for the current schema and example.',
        'For the installed binary, `lil-code api export` returns `version`, the `methods` catalog and the corresponding `descriptions` in the same order. Use [the offline OpenAPI export](/compatibility#offline) for code generation.',
        'The HTTP equivalent of `lil-code api describe project.list` is shown below. Your HTTP library should set the host and content length.',
        examples.describe,
        'Read `method`, `inputSchema`, `resultSchema` and `example` from the JSON response. Examples contain placeholder IDs. To list projects, send `{}` to `POST /v1/project.list`. A synced project may have a null path until the owner binds a local folder.',
      ],
    },
    {
      id: 'workspace',
      title: 'Build a shared sidebar',
      blocks: [
        'Check `client.current` first. The [token’s filters](/access#sidebar) determine which conversations the server returns. A client can read projects and threads before anyone connects a harness.',
        'Call `project.list` with `{}` and `thread.list` with `{"includeArchived":true}`. Keep one list keyed by `threadId` across projects and accounts. A null `projectId` means the conversation has no project.',
        'A project can have a Codex conversation and a Claude Code conversation side by side. Open each with `thread.read` using its `threadId`. Display that thread’s agent and account. Choosing a different harness for a new draft leaves both conversations with their original providers.',
        'With unfiltered `read`, fetch `sidebar.read` and match its IDs to the conversations you can see. Set archived rows aside. Show `pinnedThreadIds` first, then each section and its `threadIds` in the supplied order. Keep empty sections. Apply `groupBy` to the remaining rows and put archived rows last.',
        'For `none`, leave the remaining conversations in one list. For `project`, use `projectId`. For `host`, use `ownerId`. Compare it to the `deviceId` from `server.hello` to identify this computer. Selecting a heading only expands or collapses it.',
        'Skip `sidebar.read` with a filtered grant. Show only returned threads. Keep cached lists separate by server and grant, discard them on revocation and ignore late replies from a previous selection.',
        'With unrestricted read access, use `account.list` for names and billing methods. `agent.list` shows which tools are configured. Neither list proves a [sign-in is ready](/accounts#checking-agent-readiness). See the [CLI example](/cli#workspace) and [refresh on reconnect](/protocol#events).',
      ],
    },
    {
      id: 'organize',
      title: 'Organize conversations',
      blocks: [
        'Suppose you want a **Review** section above the remaining projects. With an unfiltered `read` and `organize` token, run this example in a disposable profile. It changes the sidebar on paired machines. These grants alone cannot send prompts, approve actions or open project files.',
        examples.createSection,
        'Replace `s1` with the returned `sectionId` and `t1` with an active `threadId` from [your list](/cli#workspace). This moves one conversation into Review and groups the rest by project. Its folder, host, account and permissions stay the same.',
        examples.moveConversation,
        'Pinning or archiving hides the original section assignment. Undo the action to show it again. To remove the assignment, use `placement` with `kind` set to `default`. Deleting a section keeps its conversations.',
        'Send `placement` on its own with `requestId` and `threadId`. A section or pin move can specify `beforeThreadId`. Use `beforeSectionId` with `section.move`. Omit the anchor to append. Retry a lost response with the identical body. If the server rejects a stale anchor, refresh and choose a new position with a new request ID.',
        'With an account or project filter, a client with `read` and `organize` can change `title`, `pinned` or `archived` on visible rows. Shared grouping, sections and placement require an unfiltered organizer.',
      ],
    },
    {
      id: 'start-a-thread',
      title: 'Start a thread',
      blocks: [
        'Check for `conversationAccess` in `server.hello`. Inspect `thread.start` and `turn.start` on the running server. If the required choices are missing, keep the draft and check your build.',
        'Use `thread.start` with a new `requestId`, the chosen `accountId` and a `prompt`. The account selects the agent and billing. If you also send `agent`, it must match the account. [API-key billing](/accounts#preferences) requires an explicit account ID.',
        'Omit `projectId` to chat without a folder. To work with files, choose a trusted project when creating the thread. See the [CLI walkthrough](/cli#account) for working examples.',
        {
          caption: 'How access applies to each message',
          columns: ['Request', 'If you omit access'],
          rows: [
            ['thread.start', 'The new thread gets none, even when a project is selected.'],
            ['turn.start', 'The next turn keeps the thread’s current permission, which could be edit.'],
          ],
        },
        'Send `access` explicitly. Use `none` for no checkout access, `read` to inspect files and `edit` to request approval for edits and commands. Display the account and exact [folder or worktree](/projects-and-threads#choose) before increasing access.',
        '[Lil Code Dev](/mac-dev#next-message) sends the composer’s choice on every message. A blank reply starts with `none`. A saved draft can restore its own choice.',
        'The receipt contains a `threadId` for the conversation and a `turnId` for this run. Use `thread.read` to check `thread.access` and each turn’s `access`. A thread without a project has a null `projectId`. Don’t infer a folder from the currently open sidebar item.',
        'The server stores an accepted prompt before replying. A receipt does not guarantee provider completion. Look for `running`, `waiting` or `stopping` while work is active. A finished turn reports `completed`, `cancelled`, `failed` or `interrupted`.',
        'Read [Manage turns](/turns) for attachments, questions and approvals. The owner runs each thread. On another computer, [ask the live owner](/pairing#respond-on-another-device) for any pending approval.',
      ],
    },
    {
      id: 'follow-up',
      title: 'Send from a second window',
      blocks: [
        'Suppose one window can edit a project. In a second window you want to ask a question without file access. Wait until the thread is idle, review its latest turn and send `turn.start` with `access` set to `none`. Use the last turn ID you reviewed for `expectedHeadTurnId`.',
        {
          language: 'JSON',
          code: JSON.stringify({
            requestId: 'reply-in-second-window', threadId: 't1', expectedHeadTurnId: 'u1',
            access: 'none', prompt: 'Explain that answer in plain language.',
          }, null, 2),
        },
        '**Swift clients.** For an optional enum such as `Access?`, writing `.none` can omit the field and keep the previous permission. Use `Access.none` and check that the JSON includes `"access":"none"`.',
        'If the other window sent first, `stale_turn` means you need to reload. Preserve the draft and confirm the intended access again. For a lost reply, [check the original request](/protocol#receipts) before sending anything else.',
        'Changing access starts a fresh provider session in the same thread. Finish or remove [queued work](/turns#queue-and-steer) first. Only the owner or a fully paired device can change access. To switch accounts or projects, start a new thread.',
      ],
    },
    {
      id: 'events',
      title: 'Watch and reconnect',
      blocks: [
        'With `read` access, open `GET /v1/events` or run `lil-code api events`. Each server-sent event is a refresh signal. Load text, actions and tool output from snapshots.',
        examples.events,
        {
          caption: 'What to refresh after a server-sent event',
          columns: ['Event', 'Client action'],
          rows: [
            ['ready', 'Refresh project.list, thread.list, the selected thread.read and, for unfiltered readers, sidebar.read. Repeat on reconnect.'],
            ['changed with projectId', 'Reload that project and any open views that depend on it.'],
            ['changed with {}', 'Refresh all visible state. A slow subscriber can receive this after falling behind.'],
            ['Disconnect', 'Mark the view as stale. Reopen the stream and refresh on ready. No replay cursor is needed.'],
          ],
        },
        'If another change arrives during a read, schedule one more refresh. Replace items by ID so streamed text appears once. Never send another prompt just to recover the display. The [Python reader](/build-a-client) shows the complete exchange.',
      ],
    },
    {
      id: 'history',
      title: 'Page through history',
      blocks: [
        '`thread.read` returns `thread`, `turns`, `items`, `pending`, `seq` and `before`. Items follow turn and position order. Compare `seq` only on the same device. Refresh `interaction.read` alongside the thread to show [plans and tools](/turns#plans-tool-activity-and-questions).',
        'Use `limit` from 1 to 100 turns. The default is 20. A page targets 8 MiB and keeps a single turn intact. Pass the returned `before` as an exclusive upper bound for the next page until it is null.',
      ],
    },
    {
      id: 'receipts',
      title: 'Retry without repeating work',
      blocks: [
        'Generate a fresh `requestId` of 1–128 bytes for each mutation. Save it privately with the method and serialized body. If a reply is lost or unreadable, [check the result first](/compatibility#retry). For a retry, send the identical request on the same profile with the same client identity. Changing a recorded input with that ID yields HTTP 409 `request_conflict`.',
        'Local database changes and receipts commit together. Receipts survive restarts and have no automatic expiry. Pairing reserves its ID before contacting the founder. For remote commands, the execution owner stores the receipt. Retry from the original controller.',
        'A database transaction can’t undo a change to a checkout or terminal. For example, Git changes, worktree removal and terminal resizing reserve the ID before acting. If you see `git_uncertain`, `worktree_uncertain` or `resize_uncertain`, inspect the current state. An unresolved reservation can survive a restart.',
        'On restart, unfinished local turns become `interrupted` and pending approvals disappear. Reload history before asking the user whether to run a new turn. The server never replays prompts on its own.',
      ],
    },
    {
      id: 'errors',
      title: 'Handle errors',
      blocks: [
        'Use the HTTP status and `error.code`. A lost response or an uncertain result can follow a successful change. Check the affected resource before retrying a write.',
        { language: 'JSON', code: JSON.stringify({ error: { code: 'forbidden', message: 'This client cannot perform that operation' } }, null, 2) },
        {
          caption: 'Recovery by HTTP status',
          columns: ['HTTP status', 'What to check'],
          rows: [
            ['400 or 413', 'For invalid_params or request_too_large, inspect the method schema and body size.'],
            ['401 or 403', 'For unauthorized or forbidden, check the token, scopes, project and account restrictions, and Origin header.'],
            ['404', 'For method_not_found, refresh discovery. For not_found, refresh state and allow time for replication.'],
            ['409', 'For busy, stale_turn, stale_approval or wrong_owner, refresh state and verify the owner. For request_conflict, recover the original input.'],
            ['500', 'For internal, inspect state. Retry a mutation only with the same ID and input.'],
            ['503', 'For owner_unavailable, check the live owner’s state. Retry from the same controller with the original input and ID.'],
          ],
        },
        'A failed turn can report `worker_failed`, `reauth_required`, `model_unavailable` or `resume_unavailable`. Losing a provider session leaves the transcript intact. Ask before starting a new thread.',
      ],
    },
    {
      id: 'limits',
      title: 'Limits in v1',
      blocks: [
        {
          caption: 'Request, concurrency and runtime limits',
          columns: ['Resource', 'Limit'],
          rows: [
            ['Request body', '1 MiB of JSON. Upload file bytes as padded base64.'],
            ['Prompt', 'Nonblank text up to 128 KiB.'],
            ['Local turns', '16 active per server and one per thread. Overlapping directories cannot have concurrent edit turns.'],
            ['Worker', 'One hour and 2 MiB of normalized output.'],
            ['Turn attachments', 'Four distinct IDs, 768 KiB total, including up to 128 KiB of text.'],
            ['Approvals and questions', 'At most five minutes. Refresh expired or stale actions.'],
          ],
        },
        'See [turns](/turns), [files and Git](/project-tools), [terminals](/terminal), [MCP](/mcp) and [local tasks](/tasks) for operation-specific limits. V1 has no automatic movement of execution ownership, founder succession or peer address migration.',
      ],
    },
  ],
}
