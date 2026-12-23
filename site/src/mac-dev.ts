import { AppWindow } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

const buildHelper = [
  'cd server &&',
  'cargo build --locked -p lil-code &&',
  'helper="$PWD/target/debug/lil-code" &&',
  'cd ../macos &&',
]

export const macDev: Guide = {
  path: '/mac-dev',
  title: 'Lil Code Dev',
  group: 'Guides',
  icon: AppWindow,
  badge: 'Development build',
  lead: 'Start a thread with or without a project. Keep your Codex and Claude Code conversations in one sidebar.',
  sections: [
    {
      id: 'first-run',
      title: 'Get Started',
      blocks: [
        'Open [Lil Code Dev built from source](/mac-dev#build). For the signed 0.1.0 (8) download, follow [Set Up Lil Code](/mac-preview#setup).',
        'Click **Get Started** on the welcome screen. The cursor lands in a draft on **New Thread**. Try typing “When would I use a Git worktree?” You can write before you install a tool, sign in or pick a folder.',
        'Open **Choose Harness** in the composer and [connect Codex or Claude Code](/mac-dev#accounts). Check the account and billing label, then press **Send**.',
        'With **No Project**, a lock shows **No project access**. [Select a project](/mac-dev#add-project) below the composer to turn that label into a permission menu.',
        'Until you connect, your draft lives only in this window. Choose **Keep Draft** if asked. The next time you open this copy, you go straight to the main window.',
      ],
    },
    {
      id: 'accounts',
      title: 'Choose a harness',
      blocks: [
        'A harness is the tool that runs a conversation. Choose **Codex** for [ChatGPT](/subscriptions#chatgpt) or **Claude Code** for [Claude.ai](/subscriptions#claude). If you’re already signed in, Lil Code [checks that login](/accounts#checking-agent-readiness) without sending your draft.',
        {
          caption: 'Connecting a tool from the composer',
          columns: ['What you see', 'What to do'],
          rows: [
            ['Connect subscription', 'Select the tool to use its local sign-in. Look for Subscription beside its name before sending.'],
            ['Install…', 'Open Installation Guide, install the native Apple silicon tool, then choose Check Again and Connect.'],
            ['Sign In to ChatGPT or Sign In to Claude Code', 'Select the prompt and finish in the browser. Cancel Sign-In keeps your draft.'],
            ['Reconnect', 'Select the saved account to check its connection again.'],
          ],
        },
        'For **Set up API billing**, see [account settings](/mac-dev#settings). You can also [find where Lil Code saves the account](/mac-dev#account-files).',
      ],
    },
    {
      id: 'threads',
      title: 'Return to a thread',
      blocks: [
        'The sidebar lists conversations across accounts, projects and hosts. Click a thread to return to its messages and draft. Click a group heading to fold or unfold it. Your conversation stays open. [Threads from another computer](/what-syncs#second-computer) open read-only.',
        'With both tools connected, ask Codex to name a feature in a project called **Notes**. Choose **New Chat with Claude Code** in the harness menu to draft release notes. Reopen the first thread in the sidebar. Replies still go to Codex with the original account and billing method.',
        'Switching harnesses keeps a new draft’s text, folder and access. Check all three before sending. In a thread, switching starts a new chat and leaves your unsent reply in the original thread.',
        'If you type before a draft loads or switch to an account that already has one, choose **Reopen Saved Draft** in the composer or the **Thread** menu. Each use opens one draft in its own window for the same account and trusted project folder or **No Project**. Nothing is merged or sent.',
        'If a thread won’t open, [reconnect its original account](/mac-dev#accounts) and check the project folder.',
      ],
    },
    {
      id: 'organize',
      title: 'Organize the sidebar',
      blocks: [
        'Right-click a thread or empty space in the sidebar and open **Grouping**. Choose **None** for a flat list, **Project** to group threads by folder or **Host** to group them by computer. This changes the list below your pinned threads and custom sections.',
        'Right-click and choose **New Section…** to create **Side Projects**. Drag a thread there or right-click the thread and choose **Move to Section → Side Projects**. Choose **Pin** to move it to the top and **Unpin** to return it to the section. **Archive** puts it under **Archived** until you choose **Restore**.',
        'To reorder pinned threads or threads in a custom section, drag one to the insertion line or right-click it and choose **Move Up** or **Move Down**. Right-click a section heading to rename, reorder or delete that section. Deleting a section keeps its threads.',
        'A thread’s host, project, checkout and account stay the same when you move it. The agent gets no extra file access. [Grouping, sections and pins sync](/what-syncs) between paired computers.',
      ],
    },
    {
      id: 'add-project',
      title: 'Choose a project on New Thread',
      blocks: [
        'Click **New Thread** at the top of the sidebar or press **⌘N**. Below the composer, look for **This Mac** and open the project picker. It says **No Project** if you haven’t picked a folder. Search by name or path. To register another folder, choose **Add Project…** and check the path in the Mac dialog. Click **Add Project** only if you trust the folder. This saves the folder without giving the agent access.',
        'With the project selected, open **No project access** in the composer and choose **Read only**. File contents may go to your provider.',
        'With file access, choose **Project folder** for the current checkout or **New Worktree** for a [separate checkout](/projects-and-threads#choose). Try “Find the instructions for running tests in the README.”',
        'To shorten the list, choose **Manage Projects…** in the project picker. Click a folder to hide or show it on this Mac. A selected folder stays visible while you use it. Hiding a folder keeps its threads and permissions intact.',
        'To start without a folder, choose **No Project** in the project picker on **New Thread**. Existing threads keep the project where they started.',
      ],
    },
    {
      id: 'next-message',
      title: 'Choose access for the next message',
      blocks: [
        'A blank reply starts with **No project access**, even after a turn that could edit files. Choose [what the agent can do](/projects-and-threads#access) for the next message. Each window keeps its own draft. A draft with text can retain its access for that account and folder.',
        'To ask for a fix, check the selected folder or worktree and choose **Ask before edits and commands**. In a compact window, look for **Ask to edit or run**.',
        'Choose **Review and Allow…** or **Review and Decline…** to check **Folder**, billing and the exact change or command. **Allow Once** covers one request. An approved edit changes that checkout. An approved command runs in a [temporary offline copy](/subscriptions#offline-tests).',
        'If **New messages arrived** appears, choose **Thread → Refresh**, read the latest reply and choose access again. For **Message unconfirmed**, check the thread first. Retry the unchanged request only if needed.',
      ],
    },
    {
      id: 'settings',
      title: 'Settings for accounts and billing',
      blocks: [
        'Choose **Manage Accounts…** in the composer or **Lil Code Dev → Settings…**. Both open **Accounts**. To switch accounts for a new chat, choose one in the composer. Adding an account here leaves any open conversation on its original account.',
        '**API usage is billed separately.** Choose **Codex API** or **OpenCode**, then **Load Accounts**. Each tool has its own list. For OpenCode v2, enter a supported model ID beginning with `openai/`.',
        'For a new key, choose **Add Account…**. All current and future [fully paired devices](/what-syncs) receive the [saved key](/accounts#portable-key). If you agree to the billing and sharing terms, check both boxes and choose **Save Account**. Saving doesn’t test the key or select the account.',
        'Select the account, check **Use this separately billed API account** and choose **Connect**. Connecting makes no billed request. Changing the account or OpenCode model clears your confirmation. Check for **API billing** before sending.',
      ],
    },
    {
      id: 'account-files',
      title: 'Where does Lil Code save my account?',
      blocks: [
        'In Finder, press **⇧⌘G** and enter `~/Library/Application Support/`. Look for the folder that belongs to your copy of Lil Code.',
        {
          caption: 'Local data folders inside Application Support',
          columns: ['Mac app', 'Folder and local index'],
          rows: [
            ['Regular Lil Code Dev', 'Lil Code Dev/Accounts.json'],
            ['Isolated Dev copy', 'Lil Code Preview <UUID>/Accounts.json'],
            ['Signed 0.1.0 (8) preview', 'Lil Code/Workspace.json'],
          ],
        },
        'A regular Dev build uses `~/Library/Application Support/Lil Code Dev/`. For an [isolated build](/mac-dev#build), look for `~/Library/Application Support/Lil Code Preview <UUID>/`. The UUID is unique to that copy.',
        '**Local index.** The JSON file lists account IDs, tool paths, project folders and, in Dev, the OpenCode model. Keep it private. It contains no API keys or subscription tokens.',
        '**Drafts in Dev.** `Accounts.json` stores `primaryEditorID`, the local ID for your main editor. [Saved drafts](/mac-dev#threads) and their access choices live in the separate `Drafts/` folder beside it.',
        '**Server database.** In the same app folder, `Local Service/state.sqlite` is encrypted. It holds [account records and their links to this device](/accounts#storage), conversation history and any portable API keys you save. Leave this file with the build that created it.',
        '**Subscription login.** The sign-in stays with the official tool, outside both files. [Codex](/subscriptions#chatgpt) uses `~/.codex/auth.json` and [Claude Code](/subscriptions#claude) uses the login Keychain on Mac. To use a second computer, [pair it](/what-syncs#second-computer) and sign in there.',
      ],
    },
    {
      id: 'side-by-side',
      title: 'Run both apps side by side',
      blocks: [
        'Check the identity of any [older local build](/mac-dev#older-builds) first. Renaming an app doesn’t separate its data.',
        'Leave the [installed preview](/mac-preview#setup) in Applications. [Build a fresh copy](/mac-dev#build) and open **Lil Code Dev.app** in the folder you chose. Look for the mint **DEV** badge on the icon. Both apps can stay open.',
        {
          caption: 'What each Mac app keeps separately',
          columns: ['Item', 'Behavior'],
          rows: [
            ['Settings and drafts', 'Each app remembers its own settings. In Application Support, Lil Code and Lil Code Dev have separate folders for setup and drafts.'],
            ['Keychain', 'Each app has its own Keychain entries for access to its local server.'],
            ['Local server', 'Each bundled helper uses a separate profile for projects, threads and accounts. Quitting an app leaves its server running.'],
            ['Updates', 'Only a configured Lil Code.app checks for preview updates. Rebuild Lil Code Dev.app to try newer code.'],
          ],
        },
        'An isolated copy also keeps its own data separate from other Dev builds. You can still [share a checkout or provider sign-in](/mac-dev#shared-projects).',
      ],
    },
    {
      id: 'build',
      title: 'Build with a fresh profile',
      blocks: [
        'Use a Mac with Apple silicon and macOS 15 or later. Install Swift 6, Xcode with the macOS 26 SDK or later and the [Rust build tools](/server#run-locally). Start at the root of the [Lil Code repository](https://github.com/851-labs/lil-code).',
        'Choose a new folder outside synced storage. The example creates **Lil Code Test** in Downloads. The script also rebuilds the app in `macos/.build`. Use a separate checkout if you need to keep a previous build there.',
        shell(
          ...buildHelper,
          'Scripts/build-preview "$helper" \\',
          '  "$HOME/Downloads/Lil Code Test"',
        ),
        'In Finder, open **Lil Code Test → Lil Code Dev.app**. This copy has its own settings, drafts, Keychain entries and server profile. Reopen this same copy to keep using that profile. For a new build, choose another unused folder.',
        '**Earlier data format?** Keep the old profile with the app that created it. Open the new copy from its destination folder. The [API and database schema](/compatibility) can change without a migration.',
      ],
    },
    {
      id: 'regular-dev',
      title: 'Reuse a regular Dev profile',
      blocks: [
        'If you’re working with a compatible Dev profile and want to keep its state, build the regular app instead. Run this from the repository root.',
        shell(
          ...buildHelper,
          'Scripts/build-app lil-code-dev \\',
          '  --local-helper "$helper"',
        ),
        'This builds the Rust server and includes it in the app. The `--local-helper` option takes an absolute path to a trusted Apple silicon helper from the same checkout. From `macos/`, run `open .build` to reveal **Lil Code Dev.app** in Finder.',
        'For a build without the helper, run `Scripts/build-app lil-code-dev` from `macos/`. This replaces the Dev bundle in the same folder. Rebuild with the helper to connect to a real project.',
        'In the current checkout, the older local command `Scripts/build-app lil-code` also builds **Lil Code Dev.app**.',
      ],
    },
    {
      id: 'older-builds',
      title: 'Identify an older local build',
      blocks: [
        'Some older ad hoc builds use the production identity. Check the bundle identifier before opening one. Replace the path below with the location of the copy you want to check.',
        shell(
          'app="/Applications/Lil Code.app"',
          'plutil -extract CFBundleIdentifier raw \\',
          '  "$app/Contents/Info.plist"',
        ),
        {
          caption: 'How to read the bundle identifier',
          columns: ['App', 'Bundle identifier'],
          rows: [
            ['Lil Code.app', 'com.dylanplayer.lil-code'],
            ['Lil Code Dev.app', 'com.dylanplayer.lil-code.dev'],
            ['Isolated Dev copy', 'com.dylanplayer.lil-code.dev.preview.<UUID>'],
          ],
        },
        'A copy with the production identifier shares the production settings, drafts and server profile even if its name includes “Dev”. Quit that copy before opening the [installed preview](/mac-preview#install). Leave the existing data in place.',
      ],
    },
    {
      id: 'shared-projects',
      title: 'What the apps can share',
      blocks: [
        '**Project files.** If you select the same checkout in both apps, an edit approved in Dev changes the files you see in Lil Code. Use a [new worktree](/projects-and-threads#choose) or another checkout to keep edits separate.',
        '**Provider usage.** Both apps can use the same [Codex or Claude Code sign-in](/subscriptions#execution-device) on this Mac. Work in either app can count against the same subscription. Check the account before sending.',
      ],
    },
  ],
}
