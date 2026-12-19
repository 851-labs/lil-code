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
        '**Preview requirements.** Check **Apple menu → About This Mac** for Apple silicon and macOS 15 or later. The preview bundles the Rust server. Install the provider’s command-line tool separately.',
        '**Planned first launch.** The current app opens sample data. In the preview, **Set Up Lil Code** will offer two ways to work. Lil Code will start or reuse a compatible local server for all your windows.',
        {
          caption: 'Choose how to work',
          columns: ['Mode', 'Account and access'],
          rows: [
            ['Local Chat', 'Use your ChatGPT subscription with Codex or your Claude.ai subscription with Claude Code. The model can’t see your checkout or run commands.'],
            ['Project Coding', 'Use an existing Codex API account. Codex can read files, edit code and run commands with your permission. API usage is billed separately.'],
          ],
        },
        'For **Local Chat**, [sign in through the provider’s tool](/accounts#using-a-local-sign-in) on each Mac where you run the provider. Chat threads use **Local** and **Read only**. Messages go to the provider and count toward your plan.',
        'The sign-in stays on this Mac. A [fully paired device](/pairing#run-on-a-paired-machine) can still use your subscription by asking this Mac to run a turn.',
      ],
    },
    {
      id: 'connect',
      title: 'Connect a project',
      blocks: [
        '**Planned setup.** Select a mode and check the detected tool. If it’s missing, click **Choose…** and select the native Codex or Claude Code executable for Apple silicon.',
        '**For Project Coding**, click **Load Accounts** and choose the Codex account to bill. If the list is empty, [configure a Codex API account](/accounts#portable-key) on this server and click **Reload Accounts**. Every fully paired device receives portable keys. Codex can send project data to OpenAI.',
        '**Choose a project folder.** Check the path before selecting **I trust this project folder**. Review what the provider can access and confirm the account. Then click **Connect**.',
        'In a new Local Chat thread, try asking “What does permission denied mean?” Include any relevant error text in your message. The model can’t open the file for you.',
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
        '**Connect is unavailable.** Check the selected tool, folder and account. Changing folders clears your trust choice. Changing providers, tools or accounts requires you to confirm provider access again.',
        '**Missing tool or expired sign-in.** Check that the provider’s CLI is installed on this Mac and signed in to the intended account. Renew the login there, then [check readiness](/accounts#checking-agent-readiness). Never copy a login file or paste a token into a thread.',
        '**Sign-in method changed.** An existing thread needs its original sign-in method. If you started with a subscription, reconnect that login. To switch to an API key, use a separate account and start a new thread.',
        '**Server access denied.** Check the device and profile first. Ask the server owner to confirm [your access](/access). Keep the profile and its lock intact.',
        '**Versions differ.** If steering is unavailable, let the current reply finish and send a follow-up. If the API is incompatible, keep your draft and [check which side needs an update](/compatibility#versions) before sending.',
        '**Update verification failed.** Keep the installed app and check again later. Leave the server profile in place.',
      ],
    },
  ],
}
