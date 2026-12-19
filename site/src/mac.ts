import { AppWindowMac } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const macPreview: Guide = {
  path: '/mac-preview',
  title: 'Mac preview',
  group: 'Guides',
  badge: 'Design preview',
  icon: AppWindowMac,
  lead: 'The Mac preview isn’t available to download yet. You can try a simulated server update today. Live account setup and installation are still in development.',
  sections: [
    {
      id: 'try-it',
      title: 'Try a simulated update',
      blocks: [
        'From the root of the [Lil Code repository](https://github.com/851-labs/lil-code), open the **Server access** example in Pixelbook. You’ll need macOS 15 or later and Swift 6.',
        shell('cd macos', 'swift run pixelbook server-access'),
        'Choose **Jump to state → Pending approval**. Review the proposed edit to `SidebarTests.swift` and choose **Deny**. Now click **Try update** to simulate restarting the idle server. Look for **Updated**.',
        'Switch to **Work in progress** to see why the update waits. Pixelbook and the [Mac app tour](/mac-app) use sample data and need no provider sign-in. You can [run the Rust server](/server) separately.',
      ],
    },
    {
      id: 'setup',
      title: 'Mac setup and first launch',
      blocks: [
        '**Preview requirements.** Check **Apple menu → About This Mac** for Apple silicon and macOS 15 or later. The preview packaging scripts include the Rust server inside the app.',
        '**Planned first launch.** Lil Code will start the bundled server or reconnect to a compatible one already running on this Mac. Windows will share it. You won’t need to start a separate server.',
        '**Choose a provider.** Install the Codex CLI or Claude Code separately and sign in through that tool on this Mac. Connect the matching account in Lil Code. A [paired computer](/what-syncs#second-computer) can see the account but needs its own local sign-in.',
        '**Start a thread.** Choose a project you trust. For a [subscription sign-in](/accounts#using-a-local-sign-in), the server requires **Local** and **Read only**. Check the provider and account, then ask “What does permission denied mean?” Real requests can cost money.',
        'This sign-in supports chat and attachments. The model can’t see your checkout, even in a Local thread. To let it read files, edit code or run tests, use a [supported API key](/accounts#accounts-and-preferences) with the right project permissions.',
      ],
    },
    {
      id: 'updates',
      title: 'Check for updates',
      blocks: [
        '**Current builds.** The **Lil Code → Check for Updates…** command is disabled in ordinary local builds because they have no update feed. Pixelbook and the app’s simulation and review modes omit the command.',
        'In a configured build, you can check while you work or give Sparkle permission to check one signed preview feed periodically. Installation is currently blocked until the app can verify the local server.',
        '**Planned installation.** Review the update and confirm **Install and Relaunch** when you’re ready. The app will check for unfinished work before restarting.',
        {
          caption: 'Why an installation may wait',
          columns: ['What’s happening', 'What to do'],
          rows: [
            ['A turn is running', 'Let it finish, including work started in another window.'],
            ['An approval is pending', 'Review the requested action. Approving or declining won’t install the update.'],
            ['A terminal is open', 'Finish your commands and exit the shell. Detaching leaves it running.'],
            ['The server changed or is offline', 'Reconnect and check the thread before trying the update again.'],
          ],
        },
        '**Lil Code update paused.** Resolve the problem in the alert, then choose **Check for Updates…** to retry. If you dismiss a resumed installer, nothing is scheduled for the next quit. Becoming idle won’t restart the app automatically.',
        'Closing a window will leave the server running. Before restarting a server, the app will check that it still manages the same [idle instance](/server-lifecycle#safe-stop). Other servers stay under their owners’ control.',
      ],
    },
    {
      id: 'relaunch',
      title: 'After a relaunch',
      blocks: [
        'The preview is designed to reopen the selected thread and keep an unsent draft on your Mac. Check the last reply before sending anything. If you lost the connection just after pressing Return, the server may already have your message.',
        'The [server profile](/server-lifecycle#profile) keeps saved projects and threads. A server restart ends terminal sessions. After an unexpected stop, a turn can show as `interrupted`. [Check the thread and working files](/compatibility#retry) before deciding whether to retry.',
      ],
    },
    {
      id: 'recovery',
      title: 'Recover a connection',
      blocks: [
        '**Missing tool or expired sign-in.** Check that the provider’s CLI is installed on this Mac and signed in to the intended account. Renew the login there, then [check readiness](/accounts#checking-agent-readiness). Never copy a login file or paste a token into a thread.',
        '**Sign-in method changed.** An existing thread needs its original sign-in method. If you started with a subscription, reconnect that login. To switch to an API key, use a separate account and start a new thread.',
        '**Server access denied.** Check the device and profile first. Ask the server owner to confirm [your access](/access). Keep the profile and its lock intact.',
        '**Versions differ.** If steering is unavailable, let the current reply finish and send a follow-up. If the API is incompatible, keep your draft and [check which side needs an update](/compatibility#versions) before sending.',
        '**Update verification failed.** Keep the installed app and check again later. Leave the server profile in place.',
      ],
    },
  ],
}
