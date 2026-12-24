# Lil Code for Mac

Run these commands from `macos/`. A normal Lil Code launch uses the bundled
Rust server. See [Testing and bundling](#testing-and-bundling) to build a
development copy with that helper. Pixelbook and Lil Code’s explicit
simulation and review modes use sample data and never start the server.

## Set up one Mac

For everyday development, [run the persistent Dev app](#running-the-development-app).
On first launch, choose **Get Started** and start typing. You can use the first window and
add a project before connecting an account or installing any tools. Future
launches go straight to the editor, even if you never connected an account.

In the composer, open **Choose Harness**. Lil Code checks which supported
tools are installed on this Mac. Choose **Codex** to use your ChatGPT
subscription or **Claude Code** to use your Claude subscription. If the
tool needs a login, choose **Sign In** to start its normal browser flow.
Lil Code checks again when the tool finishes. For missing tools, use
**Installation Guide** and **Check Again** in Accounts.

Keep typing while the account connects. Send becomes available when the
account is ready. Lil Code never submits the draft for you. Messages count
toward the selected plan. Choose **Manage Accounts…** or open **Settings**
to add accounts and review billing.

The sidebar shows conversations across accounts and projects. Select a
conversation to return to its original account, folder and checkout.
Switching harnesses on an unsent new message keeps the text, folder and access choice in
the same editor. From a conversation, choose **New Chat with Claude Code**
or another named option to start a separate chat. An unfinished reply
stays with the original conversation.

### Organize conversations

Right-click empty space in the sidebar to create a **New Section…** or
choose **Grouping → None**, **Project** or **Host** for the remaining
threads. Click a heading to expand or collapse it. Right-click a custom
heading to rename, reorder or delete the section. Deleting a section
keeps its conversations.

Drag a thread into **Pinned** or a section, or open its menu with a
right-click or **Shift-F10**. Use **Pin**, **Rename…**, **Move to Section**
or **Archive**. Choose **Move to Section → None** to return a thread to
the main list. Archived threads are available under **Archived**. Choose
**Restore** to reply. Moving or grouping a conversation leaves its account,
host, project, checkout and access unchanged.

### Projects and access

Click **New Thread** at the top of the sidebar, click the pencil in the
toolbar or press **⌘N** to start without a folder. The Changes inspector
becomes available when you send a message or open a thread.

Under the New Thread composer, open **No Project**. Search your saved
folders by name or path, or choose **Add Project…** and pick a folder you
trust. **Manage Projects…** lets you hide or show a folder in this picker.
Your conversations and permissions stay intact. The **This Mac** menu shows
the host available for new threads.

Choosing a different folder keeps your typed message and resets access to
**No project access**. Review the access control before sending. The toolbar
shows **Project / Thread**. Hover over the project name for its full path.
For another conversation in that folder, start a new thread and choose
the project below the composer.

| Access | What the agent can do |
| --- | --- |
| No project access | Use the messages in this conversation without project files or shell commands. |
| Read only | Read files in the selected project. File contents can go to the provider. |
| Ask before edits and commands | Read files and request approval for each change or command. Review the folder and proposed action before deciding. |

With project access, a new conversation can use the project folder or a
worktree from `HEAD` or a selected branch. Approved edits affect that
checkout. Commands run in a temporary offline copy and their writes stay
there. Withdrawing access affects future work. It cannot remove content
already shared with the provider. A new window starts with its own editor.
A saved draft with text can restore its access for that same account and
folder. Review it before sending.

### Optional API billing

In **Settings → Accounts**, choose **Codex API** or **OpenCode**.
OpenCode needs the native v2 executable, an OpenAI API key and an explicit
model in the form `openai/model-id`. Choose **Load Accounts** or
**Add Account…**. Saving a key requires explicit consent to separate API
billing and sharing the key with all current and future fully paired devices.
The key goes to the app-managed server through private standard input.
Saving does not test the key with OpenAI or start a turn. Select the
account to bill and confirm the billing choice. Switching to a subscription
requires choosing that account explicitly.

Lil Code keeps the local service credentials and device registration in
Keychain. The app keeps scoped client tokens in memory. On relaunch the
authenticated service returns the original token for the same device,
account, project and permissions. A revoked token stays revoked.
A missing helper, changed installation, expired login or rejected
grant requires recovery. The app never substitutes another account or agent.
Use **Thread → New Window** for an independent editor. Windows for the same
authorized project share one event stream. **Reconnect** refreshes snapshots.
An unconfirmed message requires an explicit retry with the same request ID.
Use **Load Earlier Messages** for older turns.

An earlier version of the local server can keep running after you quit.
If setup reports different provider settings or missing conversation access
support, choose **Stop Local Server…** and confirm **Stop Local Server**.
Lil Code offers this only for the exact instance it started. It saves open
drafts and refuses to interrupt active work. Choose **Connect** to start
the bundled server. For API billing, reload and select the account first.

Quitting leaves the service and running agents alone. Before connecting
an account, a draft lives only in its editor. Lil Code asks before
discarding it. Once connected, the private `Accounts.json` index remembers
the primary editor ID. Drafts and selection are stored per window and
grant under `Drafts/` in Application Support. These files are checksummed
and have owner-only permissions. They are not encrypted by the app.

If you start typing before a saved draft loads, the new text stays in
the editor. Choose **Reopen Saved Draft** in the composer or
**Thread → Reopen Saved Draft** to open the other draft in a separate
window. Only drafts for the current verified account and folder are
available. Press **⌘N** for drafts without a folder. To restore a project
conversation, select its title directly in the sidebar.

Configured builds require explicit approval before installing updates.
Lil Code saves drafts and checks for busy turns, approvals and terminals
before requesting an idle stop of its own instance. Dev never starts the
updater or shows the update command, even if a feed is present.

## Explore with sample data

```sh
swift run lil-code --simulate
swift run pixelbook transcript
```

In Pixelbook, press **⌘K** to search every page, including pages inside
collapsed groups. Return opens the selected page or matching example.
Escape returns to your previous view. **⌘F** filters just the sidebar.

The **Table of Contents** opens by default on pages with multiple examples.
Use the right toolbar button or **⇧⌘D** to hide or show it.
Select a heading or use the Up and Down
keys to move between examples. The selection follows the page as you scroll.
In a narrow window the inspector temporarily replaces the sidebar.

**Transcript** uses the same AppKit views as Lil Code. Try these seven
[local examples](Sources/Pixelbook/Examples/CodexExamples.swift) in order.

| Example | Try it |
| --- | --- |
| Completed | Open **Worked for 45s** to see the progress above the answer. |
| Work open | Expand **Searched the web 9 times**. The answer stays below the searches. |
| Searches open | Inspect a query. Close and reopen the work section. The query should stay open. |
| Rich answer | Copy the route diagram, toggle wrapping and open the linked trail notes. |
| Stopped | Open one of the 48 thumbnails. Press Escape to return to the strip. |
| Working | Find the context compaction marker and the open strip of 15 images. |
| Mixed calls | Open a command or an underlined file. The image strip stays open. |

Moving between examples preserves your changes. **Reset** restores one
example, including its scroll position, wrapping and open sections. **⌘R**
targets the focused example or the most visible one if none has focus.
It’s unavailable for examples without Reset. Nearby examples and their code
disclosures stay in place.

Choose **Transcript → Playback** for a streaming reply and a long history.
In **Long history**, scroll up and use the down arrow to jump back to the end.
Run `swift run pixelbook --review transcript`
to save all seven examples, a dark view and a compact window in
`.build/pixelbook-review/`. For timing, use [Transcript benchmarks](#transcript-benchmarks).

Open **Settings → Accounts** in simulation to compare hosts. In Pixelbook,
choose **Accounts → Server Access** or run `swift run pixelbook server-access`.
Use the table of contents to check older and newer API responses, unknown grants,
offline access, pending updates and simulated approvals. **Access changed**
withdraws permission during a decision. Reset restores just that sample.

In **Primitives**, choose **Show code** to expand a Swift usage example below
the running control. The copy button copies the entire snippet even when
collapsed. The snippets use AppKit and LilCodeUI on the main actor. They
omit gallery layout and sample feedback. Try **Grouped Form** for the
same sections, headers, footers and trailing controls used in Settings.
**Foundations → Colors** shows the system colors for the current appearance.
Select a row to copy its sRGB value, including alpha.

**Foundations → Typography** lists the system text styles and the fonts
used for replies, the composer, the sidebar and forms. It shows all six
Markdown headings and the shared body and list font. Select a row to copy
its Swift expression. For selectable prose, inline code and Swift blocks,
open **Markdown**.

**Foundations → Surfaces** compares Sidebar, Window and Popover materials.
Choose **Show code** under either example to see how to blend with the
desktop behind the window or with content inside it.

**Foundations → Markdown** renders each sample with the transcript’s reply
view. Every harness uses that view for assistant replies, both as they
arrive and when you reopen a thread. Pixelbook keeps the raw Markdown
visible and selectable below each sample.
Copy keeps the original indentation and line breaks.
Press **⌘K** to find **Paragraphs and line breaks**, **Tables**,
**Nested lists** or **Fenced code**. Resize the window to check wrapping.
Copying a rendered table as plain text separates columns with tabs.
Hover over a link in a rendered reply, or use Tab to select it and Return to open it.
Web links open in the default browser. The sample note and map open in
Pixelbook using the included content.

In Pixelbook, choose **Foundations → Symbols** or run `swift run pixelbook symbols`.
Compare the harness marks at four sizes, change the weight or select a resource
name to copy it. [HarnessSymbol](Packages/LilCodeUI/Sources/LilCodeUI/Controls/HarnessSymbol.swift)
maps provider names to [custom SF Symbols](Packages/LilCodeUI/Sources/LilCodeUI/Resources/Harness.xcassets/).
The catalog includes artwork for future harnesses. Adding a symbol does not
enable a provider or create an account.

### Transcript benchmarks

Use **Transcript → Benchmarks** for the native AppKit client. Each visit
starts a fresh process with local sample data. Run a Release build with
the window visible, the Mac plugged in, and display settings and load held
constant. The separate `--benchmark` command tests the experimental renderer.

```sh
Scripts/build-app pixelbook
bin=.build/Pixelbook.app/Contents/MacOS/pixelbook
"$bin" --transcript quick
"$bin" --transcript baseline --repeat 3
"$bin" --transcript baseline --case code
"$bin" --transcript verify
"$bin" --transcript memory
```

**Quick** checks scrolling and typing during streaming. Use **Baseline** for
sustained motion, jumps, resizing, reopening and cancellation. **Visual checks**
(`verify`) tests content, focus and selection outside timed gestures. Check
accessibility warnings with VoiceOver. **Memory** measures retained footprint
across ten open and close cycles.

**Open** includes launch through the first readable viewport. **First** is the
worst gap across six wheel steps. **Scrub** estimates moving frames per second
across the full scroll range, including initial delay. Count a changed viewport
only when AppKit draws and a Metal marker records a distinct presentation.
Typing latency includes input delivery. Check the stationary control separately.

**At 120 Hz**, target at least 119 moving frames/s, p99 gaps under 10 ms and
p95 typing and live update latency under 33 ms. A visit needs 100 samples for p95
and 1,000 for p99, so Quick alone cannot establish sustained 120 Hz. Investigate
gaps over 25 ms and missing signals. Repeat invalid timings after clearing
obstructions or thermal pressure. Blank content, lost edits and timeouts fail
regardless of speed.

Select a row to see the worst pause. **Show files** opens `report.json`,
`summary.csv` and the per-visit traces in the run folder. Summary latencies use
milliseconds and traces use monotonic seconds. Use `--output DIRECTORY` to
change the destination. The table reports medians across visits and sums blanks.

**Compare…** alternates five pairs. For confirmation, add
`--against .build/Pixelbook.app --repeat 10` to a baseline run to measure
noise against the same build, then repeat with another trusted build. Keep
fixtures and timing identical. Confirm a regression when at least eight of ten
pairs are worse and the median loss exceeds both the second-largest absolute
self-comparison change and the metric threshold (5% for time or memory, 2 FPS
for frame rate).

### Sidebar and New Thread timings

Run this from `macos` on an unlocked Mac with a 120 Hz display. Keep the
windows visible and let the test cancel its own menus and folder chooser.
Choose a new output directory for each run.

```sh
Scripts/measure-interactions /tmp/lil-code-first-pass 3
Scripts/measure-interactions /tmp/lil-code-20-rounds 20
Scripts/measure-interactions --burst /tmp/lil-code-rapid 20
Scripts/measure-interactions --sustained /tmp/lil-code-sustained 1
```

The Release build opens two test windows in sequence. The first exercises
the real AppKit views with sample conversations. The second exercises the
connected sidebar and project picker with 501 authorized summaries across
24 folders. The directory, messages and delayed responses are fixtures.
The browser selects a cached thread, visits an uncached one, switches away
and checks that a late result cannot overwrite the new selection.

Each run records an idle pass and another with 500 simulated agents. Each
agent sends 64 bytes every 50 ms through its own stream. The test checks
every byte against the final replies. It sends 120 consecutive wheel events
with a keystroke every sixth event. Other gestures normally wait for the
previous frame marker, up to 120 ms. `--burst` starts the next gesture on
the next available display callback. These tests use local fixtures.

With `--sustained`, the first round includes 7,200 wheel events and 1,200
keystrokes while replies grow. The script compares the first and last
1,200 inputs, counts distinct presentation markers and reports gaps over
12.5 ms. This distinguishes a slowdown over time from a steady delay between
input and presentation. A high frame rate can coexist with a delay of
several frames.

Open `agents-0.json` and `agents-500.json` for the first, median, p95, p99,
worst and individual timings. Compare each stage against 1,000 / 120 ms.
**Feedback ready** records the first observed state change. **Paint** records
a small AppKit mark in the same window. **Presented** uses the matching Metal
drawable to estimate when the transaction appeared. Use **control** to see
the measurement cost. A missing marker leaves presentation unconfirmed.

Inputs go directly to the native controls. The drag check includes the real
preview, destination line, autoscroll and drop logic. It omits the system
drag session. Menu and sheet visibility have separate observations. These
measurements cannot establish physical input-to-pixel latency. Add `--check`
to return a failing exit status for a missed or unconfirmed target. Invalid
runs, missing interactions and lost output always fail.

## Where the code lives

[Sources](Sources/) has one folder per Swift target. Both apps use the views in
`LilCodeClient`. [Package.swift](Package.swift) connects Lil Code to
`LilCodeLive` and gives Pixelbook and the tests an in-memory workspace
through `LilCodeFixtures`.

| Source | Swift target | What to change here |
| --- | --- | --- |
| [LilCodeApp/main.swift](Sources/LilCodeApp/main.swift) | `LilCodeApp` | Handle normal startup and the `--simulate` and `--review` flags. |
| [LilCodeClient](Sources/LilCodeClient/) | `LilCodeClient` | Edit the [sidebar](Sources/LilCodeClient/Sidebar/), [composer](Sources/LilCodeClient/Conversation/Composer/) or [settings](Sources/LilCodeClient/Settings/). |
| [LilCodeLive](Sources/LilCodeLive/) | `LilCodeLive` | Connect to the [local server](Sources/LilCodeLive/Service/) or [save and restore drafts](Sources/LilCodeLive/Drafts/). |
| [Pixelbook](Sources/Pixelbook/) | `Pixelbook` | Edit [examples](Sources/Pixelbook/Examples/), the [catalog](Sources/Pixelbook/Catalog.swift) or the [transcript benchmarks](Sources/Pixelbook/TranscriptBenchmarks/). |
| [LilCodeFixtures](Sources/LilCodeFixtures/) | `LilCodeFixtures` | Change the sample workspace shared by Pixelbook and tests. |

The [composer](Sources/LilCodeClient/Conversation/Composer/) renders choices from
[ConversationModel](Sources/LilCodeClient/Conversation/ConversationModel.swift).
[Account setup](Sources/LilCodeClient/Accounts/Setup/) uses the same model and
form with the [live client](Sources/LilCodeLive/Accounts/LiveAccountSetupClient.swift)
and the [Pixelbook example](Sources/Pixelbook/Examples/AccountSetupExample.swift).
The [tests](Tests/) mirror the Swift targets. Put
libraries you can build and test independently in [Packages](Packages/).
For example, [LilCodeUI](Packages/LilCodeUI/Sources/LilCodeUI/) provides
[ToolbarHistoryButtons](Packages/LilCodeUI/Sources/LilCodeUI/Toolbar/ToolbarHistoryButtons.swift)
for Back and Forward. [Settings](Sources/LilCodeClient/Settings/Settings.swift)
decides which section to show when you click one.

[SourceHighlights](Packages/SourceHighlights/) colors source code.
Pixelbook’s [stress test](Sources/Pixelbook/Performance/) uses
[LilCodeTranscript](Packages/LilCodeTranscript/) to lay out and draw replies.
[MarkdownBlocks](Packages/MarkdownBlocks/) parses replies for the stress test
and the [native transcript](Sources/LilCodeClient/Conversation/Transcript/) shared by
Lil Code and Pixelbook.

Feature timers use [Swift Dependencies](https://github.com/pointfreeco/swift-dependencies)
and [Clocks](https://github.com/pointfreeco/swift-clocks). Override
`continuousClock` and `uuid` when constructing a feature to control delivery,
save delays and request IDs in tests. [WindowDraftTimingTests](Tests/LilCodeLiveTests/Workspace/WindowDraftTimingTests.swift)
advances a test clock without waiting for real time. Tests that use the Rust
helper keep a continuous clock and start a new request sequence per test.
Keep credentials, grants and storage bound to the verified workspace.

### Who owns what

- Each running app owns one [DisplayPreferences](Sources/LilCodeClient/Settings/DisplayPreferences.swift).
  Native Observation updates the open sidebars, inspectors and Settings switches.
  Only the app supplies its defaults domain. Pixelbook uses in-memory settings.
- Windows on the same authorized account, project and device share one
  [WorkspaceFeed](Sources/LilCodeLive/Workspace/Feed/WorkspaceFeed.swift). A change of
  grant or verified folder creates a different scope.
- Each window owns its drafts, selected conversation and navigation history.
  AppKit keeps the editor, undo stack, marked text and scroll position.
  Tests share a sample workspace only by passing it to both windows.

### Following an editor action

1. Start in [ConversationModel](Sources/LilCodeClient/Conversation/ConversationModel.swift).
   The composer, menu and command palette use its checks for sending, stopping,
   project access and approval. An accepted action can start a scripted turn or
   go through [WindowConnection](Sources/LilCodeClient/Window/Workspace/WindowConnection.swift),
   which maps between window IDs and server IDs. Changing the account, verified
   folder or grant invalidates the mapping and isolates undo history.
2. [WindowDrafts](Sources/LilCodeClient/Conversation/Drafts/WindowDrafts.swift) owns
   edits, selection, request identity and acknowledgement for a connected
   editor. A retry keeps the original model and previous turn. A stale
   response leaves the text for review. A late receipt clears only the exact
   draft that was submitted, including its UTF-8 bytes. Views observe save
   failures and recovery without redrawing on each keystroke.
3. [LiveWindow](Sources/LilCodeLive/Workspace/LiveWindow.swift) checks the
   active grant, prepares the SDK request and flushes the draft before sending.
   Its [writer](Sources/LilCodeLive/Drafts/DraftStore.swift) is bound to one
   verified scope. Normal edits save after 250 ms. Sending, quitting and
   installing an update wait for any earlier save.
4. [Pixelbook](Sources/LilCodeFixtures/ExampleWorkspace.swift)
   uses the same editor with an in-memory writer and scripted responses.
   Reopening a displaced draft swaps it into the example’s single window.
   The app can open a separate window. The standalone simulation also
   exercises offline accounts, branch previews and local thread organization.
   Starting a new worktree requires explicit project access. An existing
   thread keeps its checkout when access is removed for the next message.

Run `swift test --no-parallel --filter 'EditorCommandTests|WindowDraftsTests'`
to check the shared decisions and inject a suspended or failing writer.
Include the [live tests](Tests/LilCodeLiveTests/Workspace/) when changing grants,
transport or persistence.

## Adding an example

Add the story in [Pixelbook/Examples](Sources/Pixelbook/Examples/) and register
it in [Catalog.swift](Sources/Pixelbook/Catalog.swift). Each entry in the
story’s `variants` array becomes an interactive section. See
[Settings](Sources/Pixelbook/Examples/WindowExamples.swift) for a client view
or [Segmented controls](Sources/Pixelbook/Examples/SegmentedExamples.swift)
for a standalone control.

Choose the layout with [`ComponentStory.previewStyle`](Sources/Pixelbook/Catalog.swift).
Controls default to a padded card with a dotted grid behind the live example.
Use `.window` for previews that fill the frame up to any source footer,
such as Split Divider and Surfaces. Use `.page` for a tool or reference table
that uses the guide’s margins. Pass `isCollapsible: false` to `ExampleSource`
when the entire source should stay visible.
[Window Panels](Sources/Pixelbook/Examples/WindowExamples.swift) uses
inactive AppKit window buttons to show where the real window controls sit.

```sh
swift run pixelbook --list
swift run pixelbook --review symbols segmented-controls markdown surfaces
```

The second command saves offscreen previews in `.build/pixelbook-review/`.
The Markdown and Surfaces previews include a second image with the table of
contents open and the first code sample expanded.

## Positioning a menu

[ComboBox](Packages/LilCodeUI/Sources/LilCodeUI/Overlays/ComboBox.swift) opens below
the button and aligns the leading edges by default. For a picker at the
bottom right of the composer, use the opposite corner.

```swift
let model = ComboBox(
    "Model", placeholder: "Search models…",
    placement: .init(side: .above, alignment: .trailing)
)
```

Set `model.placement.alignment` to `.leading`, `.center` or `.trailing`
even while the menu is open. The [Popper](Packages/LilCodeUI/Sources/LilCodeUI/Overlays/Popper.swift)
positions any AppKit view inside the window. It leaves a 4 pt gap by
default and keeps 8 pt clear at the window edges. If the menu won’t fit,
it flips to the side with more room. Adjust `gap` and `inset` on
[Placement](Packages/LilCodeUI/Sources/LilCodeUI/Overlays/PopperPlacement.swift)
to change those distances. The popper keeps clicks and scrolling inside
its bounds, including in the gaps around controls. A combo box scrolls
only when its filtered results exceed the available height.
Run `swift run pixelbook combobox` to compare alignments and try resizing
the window.

## Shared mock updates

[MockWorkspace](Sources/LilCodeClient/Conversation/Updates/MockWorkspace.swift) owns the sample
turns and shares one subscription per server, account and grant. The feed
subscribes before reading, combines changes during a read and queues one
delivery of the latest state on the main actor. Each window keeps its own
selection, drafts, undo history and scroll position. Closing the last observer
cancels reads and reconnects. Only an explicit Stop cancels a shared turn.

Run `swift test --no-parallel --filter WorkspaceTests` for the four-window
checks. They cover 500 updates to one thread and a burst across 500 threads,
including a visible pinned row. If two windows reply to the same revision,
the losing window keeps its text and resets access. It only sends again
when the user asks. These checks measure work counts. A frame
rate claim still requires measuring scrolling, typing and streaming on hardware.

## Mock helper lifecycle

In Pixelbook, open **Accounts → Server Access** and jump to **Update
available**. Choose **Try update** to simulate replacing the local instance.
Work in progress and pending approvals prevent an update. Resolving a request
never starts an update by itself.

[MockHelper](Sources/LilCodeClient/ServerAccess/MockHelper.swift) models one
profile in memory. Discovery observes it. Ensure reuses a compatible local
server and only simulates a start for a confirmed vacancy. Uncertain profiles
wait for another check. Stop requires separate management authority and
rechecks the instance and idle state together. The sample has no live process
control or service credentials.

After building Dev and Pixelbook without a helper, run
`Scripts/check-helper-layout`. It checks the
signed products, stages inert markers at `Contents/Helpers/lil-code` in two
temporary copies and verifies that each client resolves its own marker.
Run this on default ad hoc builds before staging a development helper.
The [local service controller](Sources/LilCodeLive/Service/) resolves the
bundled executable and checks the profile and service identity. It reuses
the same request ID for each scope so a restart can recover the original
grant without a separate Keychain item for each account and project.

## Standalone SDK

[Packages/LilCodeSDK](Packages/LilCodeSDK) checks the offline HTTP registry
with Apple Swift OpenAPI Generator. Lil Code uses its loopback transport.
The SDK has its own build and tests. Pixelbook uses the mock workspace
and does not link the SDK, local service controller or Sparkle.

## Testing and bundling

Run `swift test --no-parallel` for the client, local logic and Pixelbook. The AppKit tests
share the application event loop. Run a package’s tests from
its directory or use `swift test --package-path Packages/LilCodeUI`.

[Scripts/build-app](Scripts/build-app) builds **Lil Code Dev.app** and
**Pixelbook.app** in `.build/` with ad hoc signatures by default.
It links against the macOS 26 SDK or
later and targets macOS 15 and later.

The mint **DEV** badge identifies the development app. Both
`Scripts/build-app lil-code-dev` and `Scripts/build-app lil-code` build only
Dev. The two editions can run at the same time. They use separate defaults,
Keychain services, server profiles and endpoints. Each keeps its own setup,
thread selection and drafts under Application Support.

| Edition | Bundle identifier | Application Support folder |
| --- | --- | --- |
| Lil Code | `com.dylanplayer.lil-code` | `Lil Code Profile 2` |
| Lil Code Dev | `com.dylanplayer.lil-code.dev` | `Lil Code Dev` |

### Running the development app

From `macos/`, build the matching local helper and run the app.

```sh
(cd ../server && cargo build --locked -p lil-code)
Scripts/run-dev "$PWD/../server/target/debug/lil-code"
```

[Scripts/run-dev](Scripts/run-dev) keeps one copy at
`~/Library/Application Support/Lil Code Previews/Current/Lil Code Dev.app`.
Pin that copy in the Dock. Reopen it from Finder or repeat the command after
editing the client. Its preview identifier stays the same, so it keeps your
projects, accounts, conversations and drafts. Each project still needs to
match its saved folder and the local service’s trust record.

Local builds use ad hoc signing by default. To keep the same signing identity
across rebuilds, choose your team in Xcode → Settings → Apple Accounts and
create an Apple Development certificate in Manage Certificates. Save the
team’s ten-character ID as the only line of `DevelopmentTeam` beside the app
in `Current/`. The launcher requires one valid Apple Development identity
for that team and checks the signed app before replacing the old copy. If
the identity is unavailable or ambiguous, the installed app stays in place.
Remove the file to return to ad hoc signing.

Dev reconnects through the same Keychain flow as the release app. After a
signing change, macOS may ask for access to items saved by the previous
build. Declining leaves the profile intact. Verified folders appear in the
project picker under the New Thread composer.

On the first run only, you can append `--continue-from "/absolute/path/to/Lil Code Dev.app"`
to use a previous copy’s profile. Choose a signed Dev preview in a direct
subfolder of `~/Library/Application Support/Lil Code Previews/`.
The command leaves the old bundles and separate profiles in place.

The command verifies the staged build before asking older Dev previews in
that folder to quit. If you cancel Quit or the app needs more time to save,
the installed build stays in place. An unchanged build reuses its running
window. The release app, Pixelbook, other installations and background
helpers stay running.

### Isolated previews

To try a new build without opening an existing profile, use
[Scripts/build-preview](Scripts/build-preview). Build a matching helper
first, then supply a new directory outside synced folders.

```sh
(cd ../server && cargo build --locked -p lil-code)
Scripts/build-preview "$PWD/../server/target/debug/lil-code" "$HOME/Downloads/Lil Code Preview"
```

Open the copy in that directory. Each build gets a unique bundle ID,
preferences domain, Keychain service and Application Support directory.
Reopening the same copy in Finder reuses that preview’s profile. The provider
still uses its normal sign-in on this Mac. Keep older profiles with the
versions that created them. The script refuses an existing destination.

For local development, build the Rust CLI from this checkout. Pass its
absolute path to stage it in an ad hoc bundle. The build only copies the
executable. The tests below start disposable servers with in-memory
credentials and inert agents. No existing provider session is needed.

```sh
(cd ../server && cargo build --locked -p lil-code)
Scripts/build-app lil-code-dev --local-helper "$PWD/../server/target/debug/lil-code"
LIL_CODE_TEST_HELPER="$PWD/.build/Lil Code Dev.app/Contents/Helpers/lil-code" \
    swift test --force-resolved-versions --no-parallel --filter LilCodeLiveTests
swift test --package-path Packages/LilCodeUpdates --force-resolved-versions --no-parallel
```

In Pixelbook, open **Conversation → Welcome** or run
`swift run pixelbook welcome`. Choose **Get Started** and start typing.
Press **⌘R** (**View → Reset Example**)
with that example focused to replay the Metal reveal. You can also use
the circular reset button beside the example title. In **Shared history**,
switch between Codex and Claude Code conversations. Try **Composer →
Choose Harness** for account setup. Open **Sidebar → By project** to
compare two folders with the same name. Use **Sections** to drag, pin
and restore threads. **Project Bar** shows the folder and worktree
controls, including a separate simulated host example. These examples
use local samples. Run
`swift run pixelbook --review welcome composer sidebar sections context`
for offscreen review. On a machine without Metal, the AppKit prism stays
visible. With Reduce Motion enabled, the scene is still.

The tests run the bundled Rust helper and compile inert provider fixtures.
Subscription tests use a foreground server under a
temporary home with synthetic lifecycle reports. The API account test uses
the managed helper. For a packaged rehearsal, see
[the release checks](../release/REHEARSAL.md).

In `SubscriptionProjectTests`, `codexChatGPTTrustedProjectWithBundledHelper`
and `codexChatGPTNewWorktreeWithBundledHelper` drive the Mac controls through
edits, offline commands, reconnect and stop.
`claudeCodeTrustedProjectWithBundledHelper` expects macOS to reject the
unsigned Claude fixture before sign-in. A separate
`claudeCodeTrustedProjectWithScriptedServer` test exercises the successful
Mac flow with scripted responses. Neither test uses a real Claude account.

To rehearse setup recovery, set `LIL_CODE_TEST_PREVIOUS_HELPER` to the
absolute path of a trusted helper predating conversation access alongside
`LIL_CODE_TEST_HELPER` and run `--filter SetupRecoveryTests`. Without the
older binary, the test removes the new capabilities from a fixture response.

Only `Scripts/build-app lil-code --distribution` creates the ad hoc
**Lil Code.app** for packaging. For distribution follow the [release build](../release/README.md)
and [Developer ID and notarization](../release/NOTARIZATION.md) instructions.
The release pipeline signs the nested Sparkle components, framework and
service before signing the outer bundle. The local script refuses
`--developer-id` for either Lil Code target and `both` to avoid an incomplete
signature. Pixelbook can still be signed separately with
`Scripts/build-app pixelbook --developer-id` using the team and identity
variables listed in `Scripts/build-app --help`.

### Adding a resource bundle

For every new or changed bundle, including themes and fonts, test the
installed layout. Copy the bundle into `Contents/Resources`, resolve it from
the host app, and handle missing resources without trapping. Reserve
`Bundle.module` for command-line and test hosts. Some SwiftPM versions look
at the app root and fall back to an absolute path on the build machine.

Extend the [packaging check](Scripts/CheckArtwork.swift) to load the actual
assets with AppKit and exercise them in a review scene. From a disposable
checkout, copy each affected app to a fresh Applications folder outside
the checkout. Move the checkout out of reach, clear SwiftPM resource path
overrides and run the installed executable with `--review` from a temporary
working directory and home. Check the rendered assets in distribution, Dev
and Pixelbook where applicable. For example, inspect the provider mark in
`new-thread.png` and run `pixelbook --review symbols` to compare weights.
The [release review](../release/review.py) also checks the packaged
client’s images after the Swift build tree is gone.
