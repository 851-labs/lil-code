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
  lead: 'Keep Lil Code.app for everyday work. Use Lil Code Dev.app to try local changes with its own settings, drafts and server.',
  sections: [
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
