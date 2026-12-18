import { type Example, examples } from './examples.ts'
import { BookOpen, Braces, FolderGit2, Laptop, RefreshCw, Server, Terminal, type LucideIcon } from 'lucide-react'

type Behavior = 'Synced' | 'Synced, encrypted' | 'Machine-specific'
export type BehaviorTable = {
  caption: string
  columns: [string, string]
  statusIcons?: boolean
  rows: [string, string][]
}

export type Guide = {
  path: string
  title: string
  group: 'Guides' | 'Developers'
  prototype?: boolean
  icon: LucideIcon
  lead: string
  sections: {
    id: string
    title: string
    blocks: (string | Example | BehaviorTable)[]
  }[]
}

// The row order and behavior labels are part of the user-facing design.
const syncTable: BehaviorTable & { rows: [string, Behavior][] } = {
  columns: ['Item', 'Behavior'],
  statusIcons: true,
  caption: 'Sync behavior by item',
  rows: [
    ['Theme, preferences and shortcuts', 'Synced'],
    ['Accounts and supported credentials', 'Synced, encrypted'],
    ['Default models and agent preferences', 'Synced'],
    ['Projects, organization and pinned threads', 'Synced'],
    ['Conversation history and tool results', 'Synced'],
    ['Saved patches', 'Synced'],
    ['Local checkout paths', 'Machine-specific'],
    ['Running processes and terminals', 'Machine-specific'],
    ['Device identity keys', 'Machine-specific'],
  ],
}

const whatSyncs: Guide = {
  path: '/what-syncs',
  title: 'What syncs',
  group: 'Guides',
  icon: RefreshCw,
  lead: 'Paired devices will sync over direct, encrypted connections only. Your new computer can show synced threads you’ve never opened on it.',
  sections: [
    { id: 'overview', title: 'Sync overview', blocks: [syncTable] },
    {
      id: 'second-computer',
      title: 'On a second computer',
      blocks: [
        'Every fully paired computer automatically receives all supported accounts, including any you add later. If a credential is tied to one device, the provider may require a separate sign-in.',
        'Syncing a project, a saved patch or a transcript won’t copy the repository or move an active terminal. Check out the repository separately on each computer.',
      ],
    },
    {
      id: 'offline',
      title: 'When a device goes offline',
      blocks: [
        'Say your paired Mac mini is always on. Change the theme on your MacBook, let the change reach the mini, then close the MacBook. Your paired VPS can now catch up directly from the mini.',
        'If you close the MacBook before the change reaches another device, the change waits until the MacBook reconnects.',
      ],
    },
  ],
}

export const guides: Guide[] = [
  {
    path: '/',
    title: 'Introduction',
    group: 'Guides',
    icon: BookOpen,
    lead: 'Lil Code is designed for local coding agents. You’ll be able to start a thread in the terminal and continue it in the Mac app or a client you build yourself.',
    sections: [
      {
        id: 'first-thread',
        title: 'Your first thread',
        blocks: [
          'Suppose a keyboard shortcut broke after a change. Select the repository as your **project** and start a **thread** to ask “Which test covers the new thread shortcut?” Your prompt and the agent’s response make up one **turn**.',
          'Ask a follow-up in the same thread to keep the investigation together. In the [Mac app tour](/mac-app), you can try the approval step with sample data.',
        ],
      },
      {
        id: 'explore',
        title: 'Explore the proposed CLI',
        blocks: [
          'The local development build can list the methods a server offers. In the [CLI walkthrough](/cli), you’ll register a project, review a simulated action and send the test agent a follow-up.',
          examples.discover,
        ],
      },
      {
        id: 'second-device',
        title: 'Use a second computer',
        blocks: [
          'A second client on the same computer would read the same thread from the local server. For a different computer, see [what syncs between paired devices](/what-syncs).',
        ],
      },
    ],
  },
  {
    path: '/mac-app',
    title: 'Mac app tour',
    group: 'Guides',
    prototype: true,
    icon: Laptop,
    lead: 'Try a simulated edit in the Mac prototype. The sample threads run in memory, so you can review an approval and inspect a patch without signing in or changing files.',
    sections: [
      {
        id: 'start',
        title: 'Try a prompt',
        blocks: [
          'In Lil Code, press **⌘N** and select the **lil-code** project. Leave the location on **Local**. Choose **Read only**, type “Which test covers the new thread shortcut?” and press Return.',
          'Let the sample reply finish. Type a follow-up without sending it. Switch to another thread with **⌘]** and back with **⌘[**. Your draft stays in the thread while the app is open.',
        ],
      },
      {
        id: 'approve',
        title: 'Review an edit',
        blocks: [
          'Under **lil-code**, open **Cover sidebar shortcuts** and press **⇧⌘R**. Check the requested change to `Tests/SidebarTests.swift` and the folder shown under it.',
          {
            caption: 'Simulated approval outcomes',
            columns: ['Choice', 'What happens'],
            rows: [
              ['Allow once', 'The proposed test appears in Changes.'],
              ['Decline', 'The agent skips this edit.'],
            ],
          },
          'Choose **Allow once** to see the sample patch. Press **⇧⌘D** to open the inspector. Compare the new test with the existing change in `README.md`.',
        ],
      },
      {
        id: 'retry',
        title: 'Retry a failed turn',
        blocks: [
          'Press **⇧⌘D** again to close the inspector. Open **Window restoration** under **lil-mux**. Choose **Retry** to replay the interrupted sample. Press **⌃⌘.** while the reply streams to stop it.',
          'Press **⌘K** to find more commands, or **⌘,** to open Settings. The account connections in this prototype are simulated.',
        ],
      },
    ],
  },
  {
    path: '/projects-and-threads',
    title: 'Projects and threads',
    group: 'Guides',
    icon: FolderGit2,
    lead: 'A project points to a folder on your computer. A thread keeps the conversation, tool results and decisions for one task in that project.',
    sections: [
      {
        id: 'choose',
        title: 'Choose where edits go',
        blocks: [
          'Start a new thread in your project. Pick a location before sending the first prompt. In the [Mac prototype](/mac-app) these choices use sample files.',
          {
            caption: 'Where a new thread will run',
            columns: ['Location', 'Files the agent sees'],
            rows: [
              ['Local', 'Your existing checkout, including uncommitted edits.'],
              ['New Worktree', 'A separate Git checkout from a chosen commit. Your uncommitted edits stay behind.'],
            ],
          },
        ],
      },
      {
        id: 'local',
        title: 'Investigate with Local',
        blocks: [
          'If a shortcut broke after a local edit, save the file in your editor and choose **Local**. Use read access and ask the agent to compare the file with the last commit.',
          'Two threads in the same checkout see the same files. Only one Lil Code agent can write there at a time.',
        ],
      },
      {
        id: 'new-worktree',
        title: 'Try a fix in New Worktree',
        blocks: [
          'To test a fix in parallel, choose **New Worktree** and a base such as `main`. The server would prepare the checkout when you send your first prompt. Drafting alone creates no files.',
          'Grant edit access explicitly if needed. A worktree separates edits and provides no security boundary.',
        ],
      },
      {
        id: 'review',
        title: 'Review a change',
        blocks: [
          'Return to the same thread to inspect its diff and ask a follow-up. In Local, check the patch for edits made before the thread started. If you switch computers, [check what syncs](/what-syncs) before looking for the files.',
        ],
      },
    ],
  },
  whatSyncs,
  {
    path: '/cli',
    title: 'CLI walkthrough',
    group: 'Developers',
    icon: Terminal,
    lead: 'Use a local development build to register a project and start a thread. The built-in test agent simulates an approval without calling a real provider or editing files.',
    sections: [
      {
        id: 'connect',
        title: 'Start a private session',
        blocks: [
          'If you have a development build of `lil-code`, run this in a private terminal. Choose a new passphrase of at least 12 characters for this temporary profile. Keep the terminal open and its session token private.',
          examples.serve,
          'In a second terminal, use these commands in Bash or Zsh. Enter the loopback URL and session token printed at startup when prompted. The token stays out of your shell history. Then check the protocol version and inspect a read-only method.',
          examples.inspect,
        ],
      },
      {
        id: 'discover',
        title: 'Check available methods',
        blocks: [
          'Use Rex-style discovery to ask the connected server which methods it offers. Add `--json` to list or describe for machine-readable output.',
          examples.discover,
          'A method can appear in the list even if your client lacks permission to call it. If the server advertises `turn.start`, inspect its schema and example. Otherwise skip this command and continue to project registration.',
          examples.describeTurn,
          'Check the expected inputs against the example returned by the server.',
        ],
      },
      {
        id: 'register',
        title: 'Register a project',
        blocks: [
          'For this example, assume you have admin access and have reviewed a disposable Git repository at `/tmp/demo`. Use an absolute path. Only set `trusted` to true for a folder you trust on this computer.',
          examples.register,
          'Check the name, path and trust setting in the project list. Substitute the returned `projectId` for `p1` below. If your server doesn’t list the thread methods, continue with the [read-only Python client](/build-a-client).',
        ],
      },
      {
        id: 'start',
        title: 'Send the first prompt',
        blocks: [
          'The `fake` test agent treats `ask` as a request to record a simulated tool result. Choose [Local or New Worktree](/projects-and-threads) before starting the thread.',
          examples.start,
          'Keep the returned `threadId` and `turnId`. Substitute them for `t1` and `u1` in the remaining calls.',
        ],
      },
      {
        id: 'reopen',
        title: 'Reopen the thread',
        blocks: [
          'Leave the server running in the first terminal. Read the thread from any authorized client to see the transcript and pending requests.',
          examples.read,
          'Look for `waiting` and inspect the action, folder, agent and scope under `pending`. Replace `a1` with the actual `approvalId`. Send `allowOnce` only if you approve this simulated action. Choose `deny` to decline.',
          examples.approve,
        ],
      },
      {
        id: 'follow-up',
        title: 'Send a follow-up',
        blocks: [
          'Read the thread again. Once the turn is `completed`, check the diff. In a clean project the file list should be empty. The next prompt should return a new turn ID in the same thread.',
          examples.followUp,
          'Read the thread to see the test agent echo `hello`. If a submission reply is lost, retry on the same server profile with the same client, method, request ID and parameters. A new request ID could start a second turn.',
          'Keep the server open to [try the Python client](/build-a-client). When you finish, unset `LIL_CODE_TOKEN` and `LIL_CODE_URL` in the client terminal and stop the test server with Control-C.',
        ],
      },
    ],
  },
  {
    path: '/protocol',
    title: 'Server and protocol',
    group: 'Developers',
    icon: Server,
    lead: 'The Rust server is designed to keep project and thread state independent of any window. Its public HTTP API is intended for the CLI, the Mac app and independent clients.',
    sections: [
      {
        id: 'connect',
        title: 'Connect to the local server',
        blocks: [
          'Use a native client with a scoped bearer token. The draft rejects requests with a browser `Origin` header. Send the token in `Authorization` on every request, including the event stream.',
          'Send a JSON object to `POST /v1/{method}`. Start with `server.hello` and `{}` to check the version, capabilities and maximum request size. Send `{}` to `api.list` to discover method names and required permissions.',
        ],
      },
      {
        id: 'describe',
        title: 'Inspect a method',
        blocks: [
          'Here’s the HTTP equivalent of describing `project.list`. Your HTTP library should set the host and content length.',
          examples.describe,
          'Read `inputSchema`, `resultSchema` and `example` from the JSON response. For this method, send `{}` to `POST /v1/project.list`. Each visible project has an ID and a name. Its local path can be null. An admin can use `project.bind` to set the folder and trust on this computer.',
        ],
      },
      {
        id: 'events',
        title: 'Follow changes with SSE',
        blocks: [
          'With read access, open `GET /v1/events` for server-sent events (SSE). Each event tells the client when to read the latest state.',
          examples.events,
          {
            caption: 'How to handle the event stream',
            columns: ['Event', 'Client action'],
            rows: [
              ['ready', 'Fetch fresh snapshots when the connection opens, including after every reconnect.'],
              ['changed', 'Refresh the named project and affected views. An empty object means refresh all visible state.'],
              ['Disconnect', 'Mark the view as stale. Reopen the stream and refresh on ready.'],
            ],
          },
          'If more notifications arrive during a read, refresh once more after it finishes. For a thread that completed offline, fetch its latest state. Never resend a prompt to recover the view.',
        ],
      },
      {
        id: 'errors',
        title: 'Handle errors',
        blocks: [
          'Inspect the HTTP status and the API’s `error.code`. A 401 means the token is missing or invalid. For 403, check the client’s permissions and whether the request includes an Origin header.',
          'Save a fresh `requestId` with each mutation before sending it. Reusing one with different parameters returns `request_conflict`. Only repeat an identical request when recovering its receipt.',
        ],
      },
    ],
  },
  {
    path: '/build-a-client',
    title: 'Build a client',
    group: 'Developers',
    icon: Braces,
    lead: 'Write a read-only Python client that lists projects and follows changes over HTTP. This example targets the draft API and uses only the Python standard library.',
    sections: [
      {
        id: 'discover',
        title: 'Check the server first',
        blocks: [
          'Use the [CLI walkthrough](/cli) to inspect the server’s methods. The example needs `project.list`, the SSE capability and a token with read access. To follow a thread, check for `thread.read` too.',
          'In your private admin terminal, issue a token with read access to the temporary profile. To limit access to one project, include its `projectId` in the request. Keep the response private.',
          examples.issue,
          'Run the downloaded `watch.py` from a separate terminal without the admin token. Enter the port from the server’s loopback URL and the new `token` when prompted. Save `clientId` for revocation.',
        ],
      },
      {
        id: 'read',
        title: 'Read a snapshot',
        blocks: [
          'Run `python3 watch.py` to print the visible project names, or `python3 watch.py t1` to include a thread. Replace `t1` with its actual ID. To try a single read without following changes, save just this first block as `watch.py`.',
          examples.readClient,
        ],
      },
      {
        id: 'watch',
        title: 'Refresh on changes',
        blocks: [
          'The download replaces the final `refresh()` call with this block. It opens a [server-sent events](/protocol) stream and reads the latest state on each ready or changed event.',
          examples.watchClient,
          'Send a follow-up from the CLI while watching the same thread. Look for the new turn in the refreshed snapshot. Stop with Control-C. Restart the script after a disconnect to see changes you missed.',
        ],
      },
      {
        id: 'revoke',
        title: 'Revoke access',
        blocks: [
          'From the admin terminal, substitute your `clientId` for `c1`. After revocation, another request with that token should return HTTP 401.',
          examples.revoke,
        ],
      },
    ],
  },
]
