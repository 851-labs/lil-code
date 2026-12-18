# Lil Code for Mac and Playground

Open **Lil Code** to try a simulated conversation. Type a message and press Return, or select **Cover sidebar shortcuts** to review a pending approval. Open **Window restoration** to try retrying a failed turn. No project files, credentials, servers or real agents are involved.

## Main window

| Action | Shortcut |
| --- | --- |
| Start a thread in this project | ⌘N |
| Move between visible threads | ⌘[ and ⌘] |
| Send or insert a line break | Return or ⇧Return |
| Stop a simulated turn | ⌃⌘. |
| Review a pending approval | ⇧⌘R |
| Open the command palette | ⌘K |
| Toggle the sidebar | ⌃⌘S |
| Toggle the changes inspector | ⇧⌘D |
| Open Settings | ⌘. or ⌘, |

Click a project or section heading to collapse or expand it. Right-click a project or empty sidebar space for **New Section**, **Grouping** and **Properties**. Group by project or host, or choose **None** for a flat list. Hover a project to start a thread there. The panel buttons stay at opposite ends of the toolbar as the panels slide.

Right-click a thread and choose **Move to Section**. Right-click a custom heading to rename it, move it up or down, or remove it. Removing a section keeps its threads. Hover a thread to pin or archive it. Expand **Archived** to restore a thread with its draft. A thread that’s working or waiting for approval can be archived once it finishes. This organization lasts until you quit the simulation.

In **Settings**, switch between General, Accounts and Shortcuts with ⌘1, ⌘2 and ⌘3. Use ⌘[ and ⌘] to go back and forward. General saves the animation and timestamp switches locally. Simulated account connections are separate for each sample host and reset on quit.

Double-click the empty toolbar to zoom and restore the window. If you chose Minimize or No Action in **System Settings → Desktop & Dock**, the toolbar follows that choice.

Drag the inside edge of either panel to resize it. Double-click its divider to restore the default width. The inspector remembers its width while it’s closed and when you temporarily shrink the window. Click a panel button again during a slide to reverse it. In a narrow window, opening one panel makes space by closing the other. Both panels respect macOS Reduce Motion and Reduce Transparency. The round toolbar buttons use Liquid Glass on macOS 26 and later, with circular AppKit buttons on macOS 15.

## Playground

Open **Lil Code Playground** to exercise the same AppKit views with sample data. Start in **Transcript**, expand it in the sidebar, and choose a block to test it on its own. Try **Sidebar → Sections** to compare custom sections, archived threads and host groups, **Window panels → Inspector** to resize and reverse transitions, **Settings → Accounts** to switch hosts, or **Toolbar buttons** to inspect enabled and disabled states. Each example has its own in-memory settings.

## Build from the macos directory

```sh
swift run lil-code-playground
swift run lil-code-playground code
```

The optional argument selects a component by ID. To build a locally signed app for Finder, run the following using the Swift 6 toolchain and macOS SDK 26 or later. Both apps run on macOS 15 and later. The packaging script checks that the executables link against the current SDK so AppKit can use the system’s native controls.

```sh
Scripts/build-app both
open ".build/Lil Code.app"
open ".build/Lil Code Playground.app"
```

Run `swift run lil-code` for the main client without bundling. Both executables use the same `LilCode` target. Sample conversations, approvals, account connections, project choices and edits are in memory. Resetting or leaving an example discards its state. Copy buttons use the system clipboard.

## Playground controls

| Action | How |
| --- | --- |
| Find an example | ⌘F, type a name or variant, then Return. Escape clears the search. |
| Move through the filtered list | ⌘[ and ⌘] |
| Open the command palette example | ⌘K |
| Compare states | Choose a variant below the preview. |
| Try other widths | Drag either grip or the slider. Double-click a grip or press ⌘0 to fit. |
| Reset the example | ⌘R keeps the variant and selected width. |
| Toggle the grid or sidebar | ⌘G or ⌃⌘S |

## Add a component

1. Build the actual view in `Sources/LilCode`. Add a `ComponentStory` in `Sources/LilCode/Examples`. Give each story a stable ID, a concise hint, and a factory that makes fresh views for its variants.
2. Register it in `Sources/LilCodePlayground/Catalog.swift`. Parent stories can have their own preview and children. A new transcript block also needs an entry in `Block.exampleID`, `transcriptBlocks`, and the block coverage test.
3. Use `needsMeasurement` when an action changes height and `stop` to cancel ongoing work. Avoid retaining the example in view callbacks.
4. Run the tests and check the rendered previews. The review command runs offscreen, saves PNGs under `.build/playground-review/` and accepts an optional list of component IDs. Omit the IDs to render the default variant of every component.

```sh
LIL_CODE_PERF=1 swift test -c release --no-parallel
swift run lil-code --review
swift run lil-code-playground --list
swift run lil-code-playground --review transcript code panels settings toolbar sidebar sections
```

The client saves its own offscreen images under `.build/review/`. These renders use inactive windows. The desktop tint and active glass highlights depend on the Mac display and appearance settings.

## Signing and bundle IDs

| App | Bundle identifier |
| --- | --- |
| Lil Code | `com.dylanplayer.lil-code` |
| Lil Code Playground | `com.dylanplayer.lil-code.playground` |

Local builds use an ad hoc signature. They work without a development certificate. Build outside file-synced folders if a file provider adds Finder metadata to a finished bundle and breaks strict signature checks. Keep the app in a ZIP while moving it through synced storage.

For an authorized release build, the signing environment must already have the team's Developer ID Application identity and private key in its keychain. Set `APPLE_TEAM_ID` to the team ID and `APPLE_CODESIGN_IDENTITY` to the complete identity name or certificate fingerprint in that environment and run `Scripts/build-app both --developer-id`. The script checks the team and the signature of each app, enables the hardened runtime and requests a secure timestamp. A missing or ambiguous identity stops the build. No signing credentials belong in this repository.

The script does not submit a build to Apple or publish it. Keep [notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) as a separate release step.
