import { AppWindow } from 'lucide-react'
import { shell } from './examples.ts'
import type { Guide } from './guides.ts'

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
        'If you have **Lil Code.app**, leave it in Applications. [Build Lil Code Dev](/mac-dev#build) and open **Lil Code Dev.app** from `macos/.build`. Look for the mint **DEV** badge on the icon. Both apps can stay open.',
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
        'On first launch, choose your [mode and provider](/mac-preview#setup) in **Set Up Lil Code Dev**. Check the folder before choosing **Connect**. Use **Lil Code Dev → Settings…** to change your setup later.',
      ],
    },
    {
      id: 'build',
      title: 'Build Lil Code Dev',
      blocks: [
        'Use a Mac with Apple silicon and macOS 15 or later. Install Swift 6, Xcode with the macOS 26 SDK or later and the [Rust build tools](/server#run-locally). Start at the root of the [Lil Code repository](https://github.com/851-labs/lil-code).',
        shell(
          'cd macos &&',
          'cargo build --locked -p lil-code \\',
          '  --manifest-path ../server/Cargo.toml &&',
          'Scripts/build-app lil-code-dev \\',
          '  --local-helper \\',
          '  "$PWD/../server/target/debug/lil-code"',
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
