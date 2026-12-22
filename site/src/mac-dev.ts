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
  lead: 'Choose an account and start typing. Add a project when you want help with files.',
  sections: [
    {
      id: 'first-run',
      title: 'Start a chat',
      blocks: [
        'Open [Lil Code Dev built from source](/mac-dev#build). If you downloaded the signed 0.1.0 (8) preview, follow [Set Up Lil Code](/mac-preview#setup) instead.',
        'Already signed in on this Mac? On the welcome screen, choose **Continue with Codex** for ChatGPT or **Continue with Claude Code** for Claude.ai.',
        'Start typing while Lil Code connects. Try “When would I use a Git worktree?” In **Chats**, the agent has **No project access**. When the account is ready, press **Send**. Your message goes to the provider and counts toward your subscription.',
        'Next time, Lil Code tries to reopen **Chats** with your saved account. To install a tool, sign in or switch accounts, see [account options](/mac-dev#accounts).',
      ],
    },
    {
      id: 'threads',
      title: 'Return to a thread',
      blocks: [
        'The sidebar brings together the conversations you started on this Mac. Open **Chats** for conversations without a project. Select a trusted project to see its threads across accounts.',
        'For example, in a project called **Notes**, ask Codex for a name for a new feature. Start a second thread with Claude Code to draft the release notes. Both appear under **Notes**. Reopen the first thread. Replies still go to Codex, using the original account and billing method.',
        'To open a thread from another account, Lil Code checks that account and the project folder again. If it can’t reopen the thread, [reconnect the original account](/mac-dev#accounts) and check the folder. To use another harness, start a new thread and choose access again.',
      ],
    },
    {
      id: 'add-project',
      title: 'Add a project in the sidebar',
      blocks: [
        'Click the **+** button (**Add Project…**) in the sidebar. Select a folder and click **Choose**. Check the full path before clicking **Trust and Add**. The folder appears in the sidebar. The agent still can’t read its files.',
        'With the project selected, choose **Thread → New Thread**. Open **No project access** in the composer and choose **Read only**. File contents may go to your provider.',
        'For a new thread with file access, choose **Project folder** to use the current checkout or **New Worktree** for a [separate checkout](/projects-and-threads#choose). Try “Find the instructions for running tests in the README.”',
        'Select **Chats** in the sidebar to return to conversations without a project.',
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
      id: 'accounts',
      title: 'Sign in or switch accounts',
      blocks: [
        '**Missing tool.** Choose **Set up Codex** or **Set up Claude Code**, then **Installation Guide**. After installing the native tool, choose **Check Again** and **Connect**.',
        '**Sign-in needed.** Choose **Sign In with ChatGPT** or **Sign In with Claude**. Complete the provider’s sign-in in your browser. Lil Code checks the account again. See the [Codex](/subscriptions#chatgpt) and [Claude Code](/subscriptions#claude) requirements.',
        '**Switch accounts.** Open the account menu in the composer. Select a saved account or choose **Add Account…** to connect another. Check **Subscription** or **API billing** before sending. Existing threads keep their original account and billing method.',
        'For Codex or OpenCode v2 with an OpenAI API key, see [Accounts and billing](/mac-dev#settings). API use is billed separately.',
      ],
    },
    {
      id: 'settings',
      title: 'Accounts and billing',
      blocks: [
        'From the welcome screen, choose **More Options…** to add an API account. You can also open **Add Account…** in the composer.',
        '**API usage is billed separately.** Choose **Codex API** or **OpenCode**, then **Load Accounts**. Each tool has its own list. For OpenCode v2, enter a supported model ID beginning with `openai/`.',
        'For a new key, choose **Add Account…**. All current and future [fully paired devices](/what-syncs) receive the [saved key](/accounts#portable-key). If you agree to the billing and sharing terms, check both boxes and choose **Save Account**. Saving doesn’t test the key or select the account.',
        'Select the account, check **Use this separately billed API account** and choose **Connect**. Connecting makes no billed request. Changing the account or OpenCode model clears your confirmation. Existing threads keep their original billing method.',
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
        '**Local index.** The JSON file holds account IDs, tool paths and project folders. In Dev, `Accounts.json` also records the model selected for OpenCode. Keep this file private. It contains no API keys or subscription tokens.',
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
