import { AppWindowMac } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

export const macPreview: Guide = {
  path: '/mac-preview',
  title: 'Mac preview',
  group: 'Guides',
  badge: 'Design preview',
  icon: AppWindowMac,
  lead: 'The Mac preview isn’t available to download yet. You can try a simulated update in Pixelbook today. The setup and update instructions below describe the planned app.',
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
        '**Planned preview.** Check **Apple menu → About This Mac** for Apple silicon and macOS 15 or later. The app will include the Rust server and share a compatible local instance across windows. You won’t need to build a separate server.',
        '**Choose a provider.** Install Codex or Claude Code separately and sign in through that tool on this Mac. Choose the matching account in Lil Code and connect it to that sign-in. A [paired computer](/what-syncs#second-computer) can see the account but needs its own local sign-in.',
        '**Start a thread.** Choose a project you trust. Check the provider and account before sending a short question, such as “What does permission denied mean?” Real requests can cost money.',
        'A [subscription sign-in](/accounts#using-a-local-sign-in) supports chat and attachments. For a model to read project files, edit them or run tests, the current server requires a [supported API key](/accounts#accounts-and-preferences) and project access.',
      ],
    },
    {
      id: 'updates',
      title: 'Check for updates',
      blocks: [
        '**Planned preview.** Choose **Lil Code → Check for Updates…** while you work. Sparkle will also check the single signed preview feed periodically. You’ll review the update and confirm before it installs.',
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
        'Closing a window will leave the server running. When you retry, the app will check that it still manages the same [idle server](/server-lifecycle#safe-stop) before restarting it. Other servers stay under their owners’ control.',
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
        '**Sign-in expired or wrong account.** Open the provider’s CLI on this Mac, confirm who’s signed in and renew the login there. Reconnect the matching account and [check readiness](/accounts#checking-agent-readiness). Never copy a login file or paste a token into a thread.',
        '**Server access denied.** Check the device and profile first. Ask the server owner to confirm [your access](/access). Keep the profile and its lock intact.',
        '**Versions differ.** If steering is unavailable, let the current reply finish and send a follow-up. If the API is incompatible, keep your draft and [check which side needs an update](/compatibility#versions) before sending.',
        '**Update verification failed.** Keep the installed app and check again later. Leave the server profile in place.',
      ],
    },
  ],
}
