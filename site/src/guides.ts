import { type Example, type PythonFile, examples, shell } from './examples.ts'
import { BookOpen, Braces, FolderGit2, Laptop, RefreshCw, Terminal, type LucideIcon } from 'lucide-react'
import { access, accounts, pairing, server } from './server.ts'
import { lifecycle } from './lifecycle.ts'
import { subscriptions } from './subscriptions.ts'
import { macPreview } from './mac.ts'
import { macDev } from './mac-dev.ts'
import { operations } from './operations.ts'
import { integrations } from './integrations.ts'
import { protocol } from './protocol.ts'
import { compatibility } from './compatibility.ts'
import { reference, type Method } from './reference.ts'
import type { MacRelease } from './releases.ts'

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
  group: 'Guides' | 'Server' | 'Operations' | 'Developers'
  badge?: 'Simulated' | 'Design preview' | 'Development build'
  icon: LucideIcon
  lead: string
  download?: PythonFile
  sections: {
    id: string
    title: string
    macRelease?: MacRelease
    blocks: (string | Example | BehaviorTable | { download: PythonFile })[]
    methods?: Method[]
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
    ['Projects, sidebar grouping, sections and pinned threads', 'Synced'],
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
  badge: 'Design preview',
  lead: 'The server syncs directly over encrypted connections. A newly paired computer can show threads you’ve never opened on it. This table also previews how the Mac app will use sync.',
  sections: [
    { id: 'overview', title: 'Sync overview', blocks: [syncTable] },
    {
      id: 'second-computer',
      title: 'On a second computer',
      blocks: [
        'Every fully paired computer automatically receives all supported accounts, including any you add later. Saved API keys travel with them. Pair only computers you trust to use those keys.',
        'A subscription can appear in the list before you sign in. To run Codex or Claude Code on the second computer, sign in there and [connect the existing account](/accounts#using-a-local-sign-in). The provider login and its [link to this device](/accounts#storage) stay local.',
        'In [Lil Code Dev](/mac-dev#threads), right-click the [sidebar](/mac-dev#organize) and choose **Grouping → Host** to see which computer started each thread. Threads from another computer open read-only here. Return to the original computer to send a reply.',
        'Syncing a project, a saved patch or a transcript won’t copy the repository or move an active terminal. Check out the repository separately on each computer. See [pair devices](/pairing) for setup and local binding.',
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
    lead: 'Lil Code runs coding agents on your computer. Work in the Mac app, use the CLI or follow a thread from a client you build yourself.',
    sections: [
      {
        id: 'first-thread',
        title: 'Your first thread',
        blocks: [
          'A **thread** keeps a conversation together. Your prompt and the agent’s response make up one **turn**. To work with files, choose a folder as your **project** and decide [what the agent can do](/projects-and-threads#access).',
          'Ask a follow-up in the same thread to keep the investigation together. [Download the Mac preview](/mac-preview#install) to try it in your project, or explore an approval with sample data in the [Mac app tour](/mac-app).',
          'Building from source? [Open Lil Code Dev](/mac-dev#first-run) and start typing. Choose a harness in the composer and add a project when you need one.',
        ],
      },
      {
        id: 'explore',
        title: 'Try the CLI',
        blocks: [
          '[Start the development server](/server) and connect a second terminal. Follow the [CLI walkthrough](/cli) to chat without a project, then try an approval in a disposable checkout. The built-in test agent needs no provider login.',
          examples.discover,
        ],
      },
      {
        id: 'second-device',
        title: 'Use a second computer',
        blocks: [
          'A second client on the same computer reads the same thread from the local server. To use a different computer, check [what syncs](/what-syncs) before you [pair devices](/pairing).',
        ],
      },
    ],
  },
  {
    path: '/mac-app',
    title: 'Mac app tour',
    group: 'Guides',
    badge: 'Simulated',
    icon: Laptop,
    lead: 'Try a simulated edit with sample projects and threads. You can review an approval and inspect a patch without signing in, starting a server or changing project files.',
    sections: [
      {
        id: 'start',
        title: 'Try a prompt',
        blocks: [
          'On macOS 15 or later with Swift 6, run this from the root of the [Lil Code repository](https://github.com/851-labs/lil-code). The `--simulate` flag opens the app with sample data.',
          shell('cd macos', 'swift run lil-code --simulate'),
          'In Lil Code, press **⌘N** and select the **lil-code** project. Leave the location on **Local**. Choose **Read only**, type “Which test covers the new thread shortcut?” and press Return.',
          'Let the sample reply finish. Type a follow-up without sending it. Select another thread in the sidebar, then press **⌘[** to return. Your draft stays in the thread while the app is open.',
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
          'Press **⌘K** to find more commands, or **⌘,** to open Settings. In this mode, all account connections are simulated. [Try a server update](/mac-preview#try-it) to see why an approval can delay a restart.',
        ],
      },
    ],
  },
  macPreview,
  macDev,
  {
    path: '/projects-and-threads',
    title: 'Projects and threads',
    group: 'Guides',
    icon: FolderGit2,
    lead: 'A project points to a folder. A thread keeps your messages, tool results and decisions together. In development builds you can start a thread without a project.',
    sections: [
      {
        id: 'access',
        title: 'Choose project permissions',
        blocks: [
          '**Development builds.** A new thread starts with no project access, even after you [add a folder in Lil Code Dev](/mac-dev#add-project). Choose what the agent may do before sending. The [Mac preview 0.1.0 (8)](/mac-preview#setup) uses Local Chat and Project Coding.',
          {
            caption: 'Project access on the development server',
            columns: ['Permission', 'What the agent can do'],
            rows: [
              ['No project access', 'Reply to your messages without opening the checkout or running commands.'],
              ['Read only', 'Inspect files in the selected trusted folder. File contents can go to your provider.'],
              ['Ask before edits and commands', 'Read files and request individual changes or commands for your approval.'],
            ],
          },
          'For example, choose **Read only** and ask “Which test covers the new thread shortcut?” Before asking for a fix, check the full path. If the thread uses a worktree, the edit belongs there. To work in a different folder, start another thread.',
          'Choosing **No project access** on a reply prevents new file reads, edits and commands. It doesn’t erase messages, attachments or tool results already in the thread. Start a fresh thread to keep that history separate.',
        ],
      },
      {
        id: 'choose',
        title: 'Choose where edits go',
        blocks: [
          'In [Lil Code Dev](/mac-dev#add-project), choose **Read only** or **Ask before edits and commands** in a new thread to see the location picker. **Project folder** means **Local**. The [Mac app tour](/mac-app) uses sample files.',
          {
            caption: 'Where a new thread will run',
            columns: ['Location', 'Files available with access'],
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
          'If a shortcut broke after a local edit, save the file in your editor and choose **Local**. Use read access and ask the agent to find where that shortcut is handled.',
          'Two threads in the same checkout see the same files. Overlapping folders cannot run concurrent edit turns. Each thread has one execution owner and at most one active turn.',
        ],
      },
      {
        id: 'new-worktree',
        title: 'Try a fix in New Worktree',
        blocks: [
          'To test a fix in parallel, choose **New Worktree** and a base such as `main`. The server resolves that local Git ref once and creates a detached checkout when you send the first prompt. A setup failure never runs the turn in your original folder.',
          'On the development server, use `location` set to `{"kind":"newWorktree","base":"HEAD"}` with `thread.start`. Choose the trusted project and set `access` to `read` or `edit`. The default `none` can’t create a worktree. A worktree separates files but provides no security boundary.',
        ],
      },
      {
        id: 'review',
        title: 'Review a change',
        blocks: [
          'Use `project.update` to rename a project. A client with [organize access](/protocol#organize) can call `thread.update` with `pinned` or `archived`. Archiving keeps history and files. To find an archived thread, call `thread.list` with the project ID and `includeArchived` set to `true`.',
          'Open the thread to [review its saved patch](/project-tools#review-a-saved-patch). Check for preexisting edits and other changes made during the turn. If you switch computers, [check what syncs](/what-syncs) before looking for the files.',
        ],
      },
    ],
  },
  whatSyncs,
  server,
  {
    path: '/cli',
    title: 'CLI walkthrough',
    group: 'Server',
    badge: 'Development build',
    icon: Terminal,
    lead: 'Start a conversation without a folder, then reuse one account in a project. The test agent simulates an approval without calling a provider or editing files.',
    sections: [
      {
        id: 'connect',
        title: 'Start a private session',
        blocks: [
          'This walkthrough uses a [foreground server](/server). If your launcher started a [managed profile](/server-lifecycle#service-api), use its private session instead. For the foreground setup, open a second private Bash or Zsh shell with `lil-code` on its path and enter the URL and owner token at the prompts.',
          examples.inspect,
          'For the [Linux service](/linux), replace `lil-code api` with `lil-code service api` and skip exporting the owner token.',
        ],
      },
      {
        id: 'discover',
        title: 'Check available methods',
        blocks: [
          'Ask the connected server for its method list. Add `--json` to `list` or `describe` for machine-readable output.',
          examples.discover,
          'A method can appear even if your client lacks permission to call it. Inspect the schema, required grant and example for a follow-up prompt.',
          examples.describeTurn,
          'Check for `conversationAccess` in `server.hello` and `access` in the input schema. If they’re missing, check the [client and server builds](/compatibility#versions) before continuing.',
          '`api call` takes a JSON object, defaults to `{}` and accepts `-` for private stdin. Check the [API reference](/api) for field names. To inspect the installed CLI’s schemas offline, [export the catalog or OpenAPI document](/compatibility#offline).',
        ],
      },
      {
        id: 'workspace',
        title: 'List projects and conversations',
        blocks: [
          'Run these checks in your owner terminal. You can browse projects and threads before connecting a provider. These calls don’t send a prompt.',
          examples.sidebar,
          'On a fresh profile you’ll see the supported tools, but no accounts, projects or threads. `available` tells you which tools the server has configured. To [check a local sign-in](/accounts#checking-agent-readiness), use `agent.inspect`.',
          'Try these calls again after the walkthrough. Both threads appear in the same list. Join the ordered IDs in `sidebar.read` with the `thread.list` results. For a client with a [restricted grant](/access#sidebar), skip account and shared layout reads.',
        ],
      },
      {
        id: 'account',
        title: 'Chat without a project',
        blocks: [
          'In the fresh test profile, save one account for the built-in `fake` agent. Its `auth` is `none`. It needs no credential. Use a fresh `requestId` for each new action, including when you repeat a step.',
          examples.testAccount,
          'Replace `acct1` with the returned `accountId`. This first thread has no `projectId`. The agent receives your message without access to a folder.',
          examples.chat,
          'Read the reply with `thread.read` and the returned `threadId`. For a real provider, see [Agent accounts](/accounts). Keep using the test account for the next steps.',
        ],
      },
      {
        id: 'register',
        title: 'Register a project',
        blocks: [
          'This example uses the owner token. Choose an existing disposable Git repository, inspect it and replace `/tmp/demo` with its location. A project defaults to untrusted. Use an absolute path. Only set `trusted` to true for a folder you trust on this computer.',
          examples.register,
          'Registration is independent of your account. Check the name, path and trust setting in the project list. Replace `p1` with the returned `projectId`. Registering the folder gives the first thread no file access.',
        ],
      },
      {
        id: 'start',
        title: 'Start a project thread',
        blocks: [
          'Start a second thread with the same test account. Substitute its ID for `acct1` again. This example explicitly requests `edit` in the [Local checkout](/projects-and-threads#choose). The test agent treats `ask` as a simulated action requiring your approval.',
          examples.start,
          'Keep the returned `threadId` and `turnId`. Substitute them for `t1` and `u1` in the remaining calls. Other fake prompts include `question` for a plan and questions, `wait` for a cancellable partial response and `crash` for a predictable failure.',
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
          'Read the thread again. Once the turn is `completed`, check the diff. In a clean project the file list should be empty. For this reply, set `access` to `none` and replace `u1` with the last turn ID you reviewed.',
          examples.followUp,
          'Omitting `access` on a follow-up keeps the current permission. Sending `none` explicitly turns off checkout access. If another window has sent a message, `expectedHeadTurnId` lets the server reject your stale request. Refresh and check the folder and access before sending again.',
          'Read the thread to see the test agent echo `hello`. If a submission reply is lost, [check the thread before retrying](/compatibility#retry). Use the same server profile, client, method, request ID and parameters. A new request ID could start a second turn.',
          'Keep the server open to [try the Python client](/build-a-client). When you finish, unset `LIL_CODE_TOKEN` and `LIL_CODE_URL` in the client terminal. For a foreground test server, wait until it’s idle and press Control-C in its terminal. [Managed profiles and Linux services](/server-lifecycle#safe-stop) have separate stop commands.',
        ],
      },
    ],
  },
  lifecycle,
  ...integrations.filter(guide => guide.group === 'Server'),
  accounts,
  subscriptions,
  pairing,
  ...operations,
  ...integrations.filter(guide => guide.group === 'Operations'),
  protocol,
  compatibility,
  access,
  reference,
  {
    path: '/build-a-client',
    title: 'Build a client',
    group: 'Developers',
    icon: Braces,
    lead: 'Write a read-only Python client that lists projects and follows changes over HTTP. The example uses the Python 3.9+ standard library and the local v1 API.',
    download: 'watch.py',
    sections: [
      {
        id: 'discover',
        title: 'Check the server first',
        blocks: [
          'Use the [CLI walkthrough](/cli) to inspect the server’s methods. The example needs `project.list`, the SSE capability and a token with read access. To follow a thread, check for `thread.read` too. See [API compatibility](/compatibility) for older and newer builds.',
          'In the private owner terminal, replace `p1` with the registered project ID and issue a [read token](/access) for just that project. Use a new request ID each time. Keep the response private.',
          examples.issue,
          'Run the downloaded `watch.py` from a separate terminal without the owner token. Enter the port from the server’s loopback URL and the new `token` when prompted. Save `clientId` for revocation.',
        ],
      },
      {
        id: 'read',
        title: 'Read a snapshot',
        blocks: [
          'Run `python3 -I -B watch.py` to print the visible project names, or `python3 -I -B watch.py t1` to include a thread. Replace `t1` with its actual ID. To try a single read without following changes, save just this first block as `watch.py`.',
          examples.readClient,
        ],
      },
      {
        id: 'watch',
        title: 'Refresh on changes',
        blocks: [
          'Output may include private code and tool results. The download replaces the final `refresh()` call with this block. It opens a [server-sent events](/protocol) stream and reads the latest state on each ready or changed event.',
          examples.watchClient,
          'Send a follow-up from the CLI while watching the same thread. Look for the new turn in the refreshed snapshot. Stop with Control-C. Restart the script after a disconnect to see changes you missed.',
        ],
      },
      {
        id: 'review-an-approval',
        title: 'Review an approval',
        blocks: [
          '**Optional.** Keep using `watch.py` for read-only access. The separate `review.py` example can answer a [pending action](/turns#approve-continue-or-stop) on the computer running the turn.',
          { download: 'review.py' },
          'Try it with the [test agent](/cli#start). Start a fresh `ask` thread and leave the simulated action waiting. In the owner terminal, replace `p1` with your project ID and issue a separate token. Save its `clientId` for revocation. This token can answer approvals across the project.',
          examples.issueReviewer,
          'Review the script and run it in a private terminal from the download folder. Replace `t1` with your thread ID. Enter the local port and the new token at the prompts.',
          examples.review,
          'Check the agent, working folder and full action. Type `deny` to try declining the request, or `allowOnce` only if you approve that exact action. Pressing Enter alone sends no decision. When the turn ends, the script prints its saved diff if available.',
          'Without `--interactive`, the script requires a read-only project token and never answers a request. It reconnects after a dropped event stream and reads the latest snapshot.',
        ],
      },
      {
        id: 'revoke',
        title: 'Revoke access',
        blocks: [
          'From the owner terminal, substitute your `clientId` for `c1`. Revoke each token you issued, using a fresh `requestId` each time. After revocation, another request with that token should return HTTP 401.',
          examples.revoke,
        ],
      },
    ],
  },
]
