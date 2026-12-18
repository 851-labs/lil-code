# Lil Code for Mac

Run these commands from `macos/`. Both apps use local sample data.

```sh
swift run lil-code
swift run lil-code-playground segmented-controls
```

## Where the code lives

[Package.swift](Package.swift) defines one Swift package with three source targets.
Swift Package Manager looks for each target’s code in `Sources/<TargetName>`
by default. The two executables each have a `main.swift` and import the same
client module, so Playground can show the app’s controls without starting
a second app.

| Target | What to change here |
| --- | --- |
| [LilCodeApp](Sources/LilCodeApp/main.swift) | The entry point for `lil-code`. It calls [`startLilCode()`](Sources/LilCodeClient/Application/Startup.swift). |
| [LilCodeClient](Sources/LilCodeClient/) | The app’s windows, models and features. Start in [Sidebar](Sources/LilCodeClient/Sidebar/), [Composer](Sources/LilCodeClient/Composer/) or [Settings](Sources/LilCodeClient/Settings/) for changes to those features. |
| [LilCodePlayground](Sources/LilCodePlayground/) | The `lil-code-playground` entry point, guide navigation, example frames and performance tools. |

[Packages](Packages/) is where this repo keeps local dependencies. Each has
its own `Package.swift`, `Sources/` and `Tests/`.
[LilCodeUI](Packages/LilCodeUI/) provides reusable AppKit controls.
[SourceHighlights](Packages/SourceHighlights/) colors source code.
Playground’s [stress test](Sources/LilCodePlayground/Performance/) uses
[LilCodeTranscript](Packages/LilCodeTranscript/) to lay out and draw replies.
[MarkdownBlocks](Packages/MarkdownBlocks/) parses the text.

A feature folder in `LilCodeClient` can use the rest of the client’s internal
types. A separate package makes sense when the code can expose a small API
and be built and tested independently.

## Adding an example

Register the story in [Catalog.swift](Sources/LilCodePlayground/Catalog.swift).
For component guides, each entry in the story’s `variants` array becomes
an interactive section. Examples that use internal client views, such as
[Settings](Sources/LilCodeClient/Examples/WindowExamples.swift), live in
[LilCodeClient/Examples](Sources/LilCodeClient/Examples/). A guide built
from public controls can live entirely in Playground, like
[Segmented controls](Sources/LilCodePlayground/SegmentedExamples.swift).

```sh
swift run lil-code-playground --list
swift run lil-code-playground --review symbols segmented-controls
```

The second command saves offscreen previews in `.build/playground-review/`.

## Testing and bundling

Run `swift test` for the client and Playground. Run a package’s tests from
its directory or use `swift test --package-path Packages/LilCodeUI`.

[Scripts/build-app](Scripts/build-app) builds both app bundles in `.build/`
with ad hoc signatures by default. It links against the macOS 26 SDK or
later and targets macOS 15 and later.
