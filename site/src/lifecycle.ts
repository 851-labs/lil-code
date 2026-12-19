import { Power } from 'lucide-react'
import { call, shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const lifecycle: Guide = {
  path: '/server-lifecycle',
  title: 'Server lifecycle',
  group: 'Server',
  icon: Power,
  lead: 'Closing a client window leaves the server running. You can reconnect to the same thread while a turn is in progress. Stopping the server can interrupt that turn.',
  sections: [
    {
      id: 'installation',
      title: 'How you run Lil Code',
      blocks: [
        'The CLI and server share one executable. [Build or install it from source](/server#run-locally) to run your own server. Only one server can open a profile at a time.',
        {
          caption: 'Who manages the server on this computer',
          columns: ['Setup', 'What to keep running'],
          rows: [
            ['Terminal', 'Leave the server running in one terminal. Use a second terminal for client commands.'],
            ['Linux service', 'systemd manages a separate installed copy. You can close the client terminal while your user service stays active.'],
            ['Client only', 'Use the existing server’s local URL and a scoped token. Whoever runs the server manages its updates.'],
          ],
        },
        'Check the [Linux service](/linux) with `lil-code service status`. Updating the CLI leaves the installed service executable in place. For a foreground server, use the URL it printed at startup. Keep the [token](/access) private.',
      ],
    },
    {
      id: 'update-during-a-turn',
      title: 'Update during a turn',
      blocks: [
        'Suppose you update your client while an edit is waiting for approval. Leave the original server running. [Reconnect](/server#connect) and read the thread again, replacing `t1` with your thread ID.',
        shell('lil-code api call server.hello', call('thread.read', { threadId: 't1' })),
        'On Linux with the service installed, use `lil-code service api` in place of `lil-code api`. If the edit is still in `pending`, [review its details](/turns#approve-continue-or-stop) before answering. Approvals can expire while you’re away. If it’s gone, check the result. Don’t resend the original prompt.',
        'The older server may support approvals but lack steering. You can still review the edit with the right permissions. [Check compatibility](/compatibility#discovery) and wait until the server is idle before replacing it.',
      ],
    },
    {
      id: 'safe-stop',
      title: 'Stop and restart safely',
      blocks: [
        '**Linux service.** `lil-code service stop` checks for active work at the moment it stops. It refuses while a local turn, approval, terminal, pairing or another operation is active. Wait or [cancel the turn](/turns#approve-continue-or-stop) deliberately. Close finished shells. Detaching from a [terminal](/terminal) leaves it running.',
        'Use `lil-code service restart` to restart the installed copy, or follow the [upgrade steps](/linux#upgrade-or-roll-back) to replace it. Both use the same idle check.',
        '**In the foreground**, wait for work to finish before pressing **Control-C** in the server terminal. This stops the process even when busy. A system shutdown can also interrupt work.',
        'After a restart, reconnect with the current URL and credentials. The owner token changes. The server marks any local turn still active in the saved profile as `interrupted` and clears pending approvals. Check the thread and working files before starting another turn.',
      ],
    },
    {
      id: 'profile',
      title: 'What the profile keeps',
      blocks: [
        'Reopen the same profile with its passphrase to find saved projects and threads. Device identity keys, checkout paths and request receipts [stay local](/what-syncs). A live terminal cannot resume across a server restart.',
        'Back up the profile before updating. Tests reopened copies of older profiles after a clean stop. Device identity, trusted projects, scoped access, thread history and receipts survived. All used the same database format (schema 1).',
        'The server refuses a newer schema it cannot read. These tests don’t cover migrations, interrupted upgrades or downgrades. Rolling back the executable leaves database changes in place.',
      ],
    },
    {
      id: 'mac-helper',
      title: 'Planned Mac helper',
      blocks: [
        'The [Mac app](/mac-app) and Pixelbook use mock data. The plan is to bundle a server with the app. Closing the last window would disconnect the client and leave the server running.',
        {
          caption: 'Planned behavior of the Mac service manager',
          columns: ['Step', 'Planned behavior'],
          rows: [
            ['Discover', 'Check the profile for a running server without starting one or changing files.'],
            ['Ensure', 'Reuse a compatible server. If two windows open together, recheck and start one helper only if the profile is unused.'],
            ['Explicit stop', 'Confirm the app still manages the same authenticated server and it is idle. Leave independently started servers alone.'],
          ],
        },
        'A timeout or failed authentication leaves the server’s state uncertain. Retry the connection or recover access before taking action. A port or process ID alone cannot establish ownership.',
        '**What we tested.** In a command-line experiment outside the app, an updated client found the same pending approval on the original server. The test launcher refused to stop a busy server or act on an outdated request.',
      ],
    },
  ],
}
