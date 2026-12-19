# Lil Code for Mac

Run these commands from `macos/`. Both apps use local sample data.

```sh
swift run lil-code
swift run pixelbook transcript
```

In Pixelbook, open **Transcript** and use **Jump to state** to explore all
seven [Codex transcript examples](Docs/CodexTranscript.md). Expand **Worked
for 45s**, open the nine searches, inspect a query, or jump to **Mixed calls**
to open sample files and command details. Select a thumbnail to preview it.
Escape returns to the strip. The toolbar reset button restores the examples.

The two working examples pause at their reference times. Choose **Playback**
under Transcript for a streaming reply and a long history. Run
`swift run pixelbook --review transcript` to render all seven states,
a dark appearance and a compact window under `.build/pixelbook-review/`.

Open **Settings → Accounts** in Lil Code to compare hosts. In Pixelbook,
choose **Accounts → Server access** or run `swift run pixelbook server-access`.
Use **Jump to state** to check older and newer API responses, unknown grants,
offline access, pending updates and simulated approvals. **Access changed**
withdraws permission during a decision. Reset restores the original samples.

In Pixelbook, choose **Foundations → Symbols** or run `swift run pixelbook symbols`.
Compare the harness marks at four sizes, change the weight or select a resource
name to copy it. [HarnessSymbol](Packages/LilCodeUI/Sources/LilCodeUI/HarnessSymbol.swift)
maps provider names to [custom SF Symbols](Packages/LilCodeUI/Sources/LilCodeUI/Resources/Harness.xcassets/).
The catalog includes artwork for future harnesses. Adding a symbol does not
enable a provider or create an account.

## Where the code lives

[Package.swift](Package.swift) defines one Swift package with three source targets.
Swift Package Manager looks for each target’s code in `Sources/<TargetName>`
by default. The two executables each have a `main.swift` and import the same
client module, so Pixelbook can show the app’s controls without starting
a second app.

| Target | What to change here |
| --- | --- |
| [LilCodeApp](Sources/LilCodeApp/main.swift) | The entry point for `lil-code`. It calls [`startLilCode()`](Sources/LilCodeClient/Application/Startup.swift). |
| [LilCodeClient](Sources/LilCodeClient/) | The app’s windows, models and features. Start in [Sidebar](Sources/LilCodeClient/Sidebar/), [Composer](Sources/LilCodeClient/Composer/) or [Settings](Sources/LilCodeClient/Settings/) for changes to those features. |
| [Pixelbook](Sources/Pixelbook/) | The `pixelbook` entry point, guide navigation, example frames and performance tools. |

[Packages](Packages/) is where this repo keeps local dependencies. Each has
its own `Package.swift`, `Sources/` and `Tests/`.
[LilCodeUI](Packages/LilCodeUI/) provides reusable AppKit controls.
[SourceHighlights](Packages/SourceHighlights/) colors source code.
Pixelbook’s [stress test](Sources/Pixelbook/Performance/) uses
[LilCodeTranscript](Packages/LilCodeTranscript/) to lay out and draw replies.
[MarkdownBlocks](Packages/MarkdownBlocks/) parses replies for the stress test
and the [native transcript](Sources/LilCodeClient/Transcript/) shared by
Lil Code and Pixelbook.

A feature folder in `LilCodeClient` can use the rest of the client’s internal
types. A separate package makes sense when the code can expose a small API
and be built and tested independently.

## Adding an example

Register the story in [Catalog.swift](Sources/Pixelbook/Catalog.swift).
For component guides, each entry in the story’s `variants` array becomes
an interactive section. Examples that use internal client views, such as
[Settings](Sources/LilCodeClient/Examples/WindowExamples.swift), live in
[LilCodeClient/Examples](Sources/LilCodeClient/Examples/). A guide built
from public controls can live entirely in Pixelbook, like
[Segmented controls](Sources/Pixelbook/SegmentedExamples.swift).

```sh
swift run pixelbook --list
swift run pixelbook --review symbols segmented-controls
```

The second command saves offscreen previews in `.build/pixelbook-review/`.

## Positioning a menu

[ComboBox](Packages/LilCodeUI/Sources/LilCodeUI/ComboBox.swift) opens below
the button and aligns the leading edges by default. For a picker at the
bottom right of the composer, use the opposite corner.

```swift
let model = ComboBox(
    "Model", placeholder: "Search models…",
    placement: .init(side: .above, alignment: .trailing)
)
```

Set `model.placement.alignment` to `.leading`, `.center` or `.trailing`
even while the menu is open. The [Popper](Packages/LilCodeUI/Sources/LilCodeUI/Popper.swift)
positions any AppKit view inside the window. It leaves a 4 pt gap by
default and keeps 8 pt clear at the window edges. If the menu won’t fit,
it flips to the side with more room. Adjust `gap` and `inset` on
[Placement](Packages/LilCodeUI/Sources/LilCodeUI/PopperPlacement.swift)
to change those distances. Run `swift run pixelbook combobox` to compare
alignments and try resizing the window.

## Shared mock updates

[MockWorkspace](Sources/LilCodeClient/Updates/MockWorkspace.swift) owns the sample
turns and shares one subscription per server, account and grant. The feed
subscribes before reading, combines changes during a read and queues one
delivery of the latest state on the main actor. Each window keeps its own
selection, drafts, undo history and scroll position. Closing the last observer
cancels reads and reconnects. Only an explicit Stop cancels a shared turn.

Run `swift test --no-parallel --filter WorkspaceTests` for the four-window
checks. They cover 500 updates to one thread and a burst across 500 threads,
including a visible pinned row. These checks measure work counts. A frame
rate claim still requires measuring scrolling, typing and streaming on hardware.

## Mock helper lifecycle

In Pixelbook, open **Accounts → Server access** and jump to **Update
available**. Choose **Try update** to simulate replacing the local instance.
Work in progress and pending approvals prevent an update. Resolving a request
never starts an update by itself.

[MockHelper](Sources/LilCodeClient/Compatibility/MockHelper.swift) models one
profile in memory. Discovery observes it. Ensure reuses a compatible local
server and only simulates a start for a confirmed vacancy. Uncertain profiles
wait for another check. Stop requires separate management authority and
rechecks the instance and idle state together. The sample has no live process
control or service credentials.

After building both apps, run `Scripts/check-helper-layout`. It checks the
signed products, stages inert markers at `Contents/Helpers/lil-code` in two
temporary copies and verifies that each client resolves its own marker.
The normal bundles contain no helper. A future integration still needs a
trusted distribution and signing path, protected credentials and an explicit
connection to the server’s lifecycle operations.

## Standalone SDK

[Packages/LilCodeSDK](Packages/LilCodeSDK) checks the offline HTTP registry
with Apple Swift OpenAPI Generator and an in-memory transport. It has its own
build and tests. Neither Lil Code nor Pixelbook depends on this package.
Both apps use the mock workspace.

## Testing and bundling

Run `swift test` for the client and Pixelbook. Run a package’s tests from
its directory or use `swift test --package-path Packages/LilCodeUI`.

[Scripts/build-app](Scripts/build-app) builds both app bundles in `.build/`
with ad hoc signatures by default. It links against the macOS 26 SDK or
later and targets macOS 15 and later.

For Lil Code distribution follow the [release build](../release/README.md)
and [Developer ID and notarization](../release/NOTARIZATION.md) instructions.
The release pipeline signs the nested Sparkle components, framework and
service before signing the outer bundle. The local script refuses
`--developer-id` for `lil-code` and `both` to avoid producing an incomplete
signature. Pixelbook can still be signed separately with
`Scripts/build-app pixelbook --developer-id` using the team and identity
variables listed in `Scripts/build-app --help`.
