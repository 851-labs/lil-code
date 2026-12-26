import { AppWindowMac } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'
import { macReleases, signedFeed } from './releases.ts'

export const macPreview: Guide = {
  path: '/mac-preview',
  title: 'Mac preview',
  group: 'Guides',
  icon: AppWindowMac,
  lead: 'These steps are for the signed Mac app, version 0.1.0 (8). It includes its own local server. Use Codex or Claude Code to chat, review edits and run tests.',
  sections: [
    {
      id: 'install',
      title: 'Download and install',
      macRelease: macReleases.find(release => release.build === signedFeed?.build),
      blocks: [
        '**There is no download right now.** The first Mac app was withdrawn while a new one is being written. Copies that are already installed keep working, without updates. The steps below are for those.',
        'To install the Mac preview, check **Apple menu → About This Mac** for Apple silicon and macOS 15 or later. If you have an older local copy, [check its app identity](/mac-dev#older-builds) first.',
        'Open the disk image and drag **Lil Code.app** to **Applications**. Eject the image.',
        'Install [Codex](/subscriptions#chatgpt) or [Claude Code](/subscriptions#claude) separately. For subscription access, sign in with the matching command-line tool on this Mac.',
        'Open **Lil Code** from Applications. In **Set Up Lil Code**, [choose a mode and provider](/mac-preview#setup). Check the detected tool, select a folder you trust and [connect](/mac-preview#connect). Start a new thread when you’re ready.',
        'Install the first preview manually. For later versions, use [Check for Updates…](/mac-preview#updates) in the installed app and confirm before installing.',
      ],
    },
    {
      id: 'build-eight',
      title: 'Preview notes for 0.1.0 (8)',
      blocks: [
        'Build 8 is the first public Mac preview. Use your subscription to chat or work with files in a trusted project. To try source changes separately, use a [local build](/mac-preview#build).',
        {
          caption: 'What to try in Lil Code for Mac',
          columns: ['Task', 'How it works'],
          rows: [
            ['Ask a question', 'Use Codex with ChatGPT or Claude Code with Claude.ai. In chat, the model gets your messages without access to project files.'],
            ['Work in a project', 'Trust a folder and start a thread in your checkout or a new worktree. The agent can read files. Review each proposed edit and command.'],
            ['Return to a thread', 'Open a second window with its own draft. The local server keeps active turns running when you quit the app.'],
          ],
        },
        '**Known limits.** Approved edits change your files. Subscription commands run in a [temporary offline copy](/subscriptions#offline-tests). A Codex API key uses separate billing.',
        '**Install checks.** We installed the signed app in Finder and recovered a draft after quitting and reopening it. That check ran offline with a test provider. We tested [both subscriptions](/subscriptions#project-access) separately with the bundled server.',
        'Install this first preview from the disk image. We haven’t tested an upgrade between two notarized builds.',
      ],
    },
    {
      id: 'build',
      title: 'Build a local copy',
      blocks: [
        'To try source changes, [build Miso Dev with its helper](/mac-dev#build). You can [run both apps side by side](/mac-dev#side-by-side) with separate settings and drafts. Check the folder and account if you use the same project in both.',
        'To look around without a provider account or a live project, follow the [simulated app tour](/mac-app).',
      ],
    },
    {
      id: 'setup',
      title: 'Mac setup and first launch',
      blocks: [
        'In **Set Up Lil Code** on build 8, choose how you want to work. Install the provider’s command-line tool separately. You can change your choice later in **Settings…** in the app menu. Building from source? See [Miso Dev](/mac-dev).',
        {
          caption: 'Choose how to work',
          columns: ['Mode', 'Account and access'],
          rows: [
            ['Local Chat', 'Use your ChatGPT subscription with Codex or your Claude.ai subscription with Claude Code. The model can’t see your checkout or run commands.'],
            ['Project Coding', 'Use a supported subscription or a Codex API key. The agent can read project files and request edits or commands. API usage is billed separately.'],
          ],
        },
        'For a subscription, choose **Codex · ChatGPT** or **Claude Code**. Check the detected tool. If it’s missing, click **Choose…** and select the native Codex or signed Claude Code executable for Apple silicon.',
        'Sign in with [ChatGPT](/subscriptions#chatgpt) or [Claude.ai](/subscriptions#claude) on this Mac. Even in Local Chat, messages go to your provider and count toward your plan.',
        'Both subscriptions support [project work](/subscriptions#project-access) in this preview. [Local preview build 5](/subscriptions#build-five) only supports subscriptions for Local Chat.',
        'To use your sign-in, skip API setup and [connect a project](/mac-preview#connect). To pay for API use separately, choose **Codex API key** and [select or add an account](/mac-preview#add-codex-account).',
        'Sign in separately on each computer that runs the provider. A [fully paired device](/pairing#run-on-a-paired-machine) can use your subscription by asking this Mac to run a turn. Your sign-in stays here.',
      ],
    },
    {
      id: 'add-codex-account',
      title: 'Add a Codex account',
      blocks: [
        'In **Project Coding**, select **Codex API key**. Click **Load Accounts** to see the Codex API accounts on this Mac’s Lil Code server. If yours is listed, you’re ready to connect a project.',
        'Choose **Add Account…** to open **Add Codex Account**. Enter your key in the **OpenAI API key** field. Keep it out of chat messages.',
        '**Review both checkboxes.** API use is billed separately from ChatGPT. All current and future [fully paired devices](/pairing) receive this key. If you don’t want to share it with all of them, choose **Cancel**.',
        'If you agree, check both boxes and choose **Save Account**. The server saves the key without contacting OpenAI or testing it. Saving doesn’t select the account, trust a folder or send a message.',
        'The list refreshes after saving. On a fresh profile, look for **Codex API 1**. If Lil Code can’t confirm the save, choose **Reload Accounts** and check the list before trying again.',
      ],
    },
    {
      id: 'connect',
      title: 'Connect a project',
      blocks: [
        '**Check the account.** A subscription uses the current CLI sign-in on this Mac. For an API key, open **Choose an account** and select the account to bill.',
        '**Choose a project folder.** Check the path. In Local Chat, select **I trust this project folder**. In Project Coding, select **I trust this folder for project coding**. Project Coding can send file contents to the provider.',
        '**Confirm the subscription.** For Project Coding, check **Use my ChatGPT subscription for coding in this project** or the equivalent **Claude.ai** choice. Local Chat asks for permission to chat only.',
        '**If you chose an API key**, confirm **Use this separately billed Codex API account on this Mac**.',
        'Click **Connect** once you’ve checked the folder and billing choice. Changing providers or billing requires fresh consent.',
        '**Local Chat.** In a new thread, try asking “What does permission denied mean?” Include the relevant error text. The model can’t open the file for you.',
        '**Project Coding.** Start a new thread. Pick [Local or New Worktree](/projects-and-threads#choose). For a separate checkout, try **New Worktree** from `HEAD`. Ask “Find the first example in the README and propose a small correction.”',
        'With a subscription, **Project Coding** includes file access and approval requests. With a Codex API account, choose **Read only** or **Read and edit** before the first message.',
      ],
    },
    {
      id: 'approvals',
      title: 'Review a proposed action',
      blocks: [
        'Choose **Review and Allow…** or **Review and Decline…** to inspect the request. Check the folder and exact change or command. Confirm with **Allow Once** or **Decline**. Each decision applies to one request.',
        'With a [subscription](/subscriptions#project-access), approved file edits persist in your checkout. Commands run in a temporary offline copy. Check [what a test can use](/subscriptions#offline-tests) if it fails to find dependencies.',
        'To continue an existing conversation, use its original account and mode. Open **Local Chat** to return to an isolated chat. Switching to **Project Coding** never grants that chat access to files.',
      ],
    },
    {
      id: 'updates',
      title: 'Check for updates',
      blocks: [
        '**Local builds.** [Miso Dev](/mac-dev#side-by-side) has no update feed and omits **Check for Updates…**. Older local copies of **Lil Code.app** can show the command disabled. Pixelbook and the app’s simulation and review modes skip updates.',
        '**Configured builds.** Choose **Lil Code → Check for Updates…** while you work or give Sparkle permission to check one signed preview feed periodically. Review the update and choose **Install and Relaunch** to confirm. Lil Code saves your drafts and checks for unfinished work first.',
        {
          caption: 'Why an installation may wait',
          columns: ['What’s happening', 'What to do'],
          rows: [
            ['A turn is running', 'Let it finish, including work started in another window.'],
            ['An approval is pending', 'Review the requested action. Approving or declining won’t install the update.'],
            ['A terminal is open', 'Finish your commands and exit the shell. Detaching leaves it running.'],
            ['A message is unconfirmed', 'Check the thread and retry the original request if needed.'],
            ['A draft couldn’t be saved', 'Keep the window open. Check local storage and choose Try again.'],
            ['The server changed or is offline', 'Reconnect and check the thread before trying the update again.'],
          ],
        },
        '**Lil Code update paused.** Resolve the problem in the alert, then choose **Check for Updates…** to retry. If you dismiss a resumed installer, nothing is scheduled for the next quit. Becoming idle won’t restart the app automatically.',
        'Before installation, Lil Code asks the [server it manages](/server-lifecycle#safe-stop) to stop. The server checks again that it’s idle. External and remote servers keep running.',
      ],
    },
    {
      id: 'relaunch',
      title: 'After a relaunch',
      blocks: [
        'Closing a window or quitting Lil Code leaves the server and active turns running. On launch, Lil Code reopens your last verified setup. Each window keeps its selected thread and unsent drafts in private files on your Mac. Lil Code does not encrypt draft files.',
        'Use **Thread → New Window** for a separate draft. Choose **Thread → Load Earlier Messages** to read older turns.',
        '**Message unconfirmed.** If the connection dropped just after you sent a message, the server may already have it. Choose **Reconnect** if offered, then **Thread → Refresh**. Check the thread before choosing **Retry the same request**. Leave the message unchanged so Lil Code can reuse its request ID.',
        'The [server profile](/server-lifecycle#profile) keeps saved projects and threads. A server restart ends terminal sessions. After an unexpected stop, a turn can show as `interrupted`. [Check the thread and working files](/compatibility#retry) before deciding whether to retry.',
      ],
    },
    {
      id: 'recovery',
      title: 'Recover a connection',
      blocks: [
        '**Connect is unavailable.** Check the selected tool, folder and account. Changing folders clears your trust choice. Changing providers, tools or accounts requires you to confirm provider access again.',
        '**Missing helper.** For a local build, [rebuild Dev with its helper](/mac-dev#build) and open the resulting app bundle. Running the Swift executable alone leaves out the server.',
        '**Missing tool or expired sign-in.** Check the provider’s CLI and renew the login there, then choose **Retry**. If needed, [check readiness](/accounts#checking-agent-readiness). Never copy a login file or paste a token into a thread.',
        '**Server update required.** Keep your draft and [check project support](/subscriptions#project-access) for the selected provider. If an older server is still running, [restart it from setup](/mac-preview#stop-local-server). Lil Code won’t switch to a paid API account for you.',
        '**Sign-in method changed.** An existing thread needs its original sign-in method. [Reconnect a subscription](/subscriptions#reconnect) on the computer that runs the turn. To switch to an API key, use a separate account and start a new thread.',
        '**Server access denied.** Check Keychain access, then open **Settings…** to confirm the project and account. Ask the server owner to confirm [your access](/access). Keep the profile and its lock intact.',
        '**Versions differ.** Keep your draft and [check which side needs an update](/compatibility#versions). Reconnect before sending.',
        '**Update verification failed.** Keep the installed app and check again later. Leave the server profile in place.',
      ],
    },
    {
      id: 'stop-local-server',
      title: 'Stop a local server after an upgrade',
      blocks: [
        'An older server can keep running after you quit Lil Code. If setup reports different provider settings or missing Project Coding support, Lil Code checks that it started this exact server before offering to stop it.',
        'Finish active turns, review pending approvals and exit open server terminals. Choose **Stop Local Server…** to open the dialog. Choose **Cancel** to keep working or **Stop Local Server** to confirm.',
        'Lil Code saves open drafts. If a draft can’t be saved or the server is busy, the server keeps running. A successful stop disconnects all windows using that server.',
        'For a subscription, choose **Connect** to start the bundled server. For a Codex API key, choose **Load Accounts**, select the account to bill and [confirm access](/mac-preview#connect) before connecting.',
        'If Lil Code can’t verify the server, ask its owner to stop it when idle. Leave the profile and its lock in place.',
      ],
    },
    {
      id: 'try-it',
      title: 'Simulate an update in Pixelbook',
      blocks: [
        'To see why an update can wait, open the **Server Access** example in Pixelbook. Run this from the repository root with Swift 6 on macOS 15 or later.',
        shell('cd macos', 'swift run pixelbook server-access'),
        'Choose **Jump to state → Pending approval**. Review the proposed edit to `SidebarTests.swift` and choose **Deny**. Now click **Try update** to simulate restarting the idle server. Look for **Updated**.',
        'Switch to **Work in progress** and try again. Pixelbook uses sample data. It never starts or replaces your server.',
      ],
    },
    {
      id: 'build-seven',
      title: 'Internal build 7',
      blocks: [
        'Version 0.1.0 (7) was for internal testing only. We tested the bundled helper separately from the Mac interface across six turns with [both subscription sign-ins](/subscriptions#project-access).',
        'For the first public preview, see the [build 8 notes](/mac-preview#build-eight) and [installation steps](/mac-preview#install).',
      ],
    },
  ],
}
