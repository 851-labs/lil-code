# Structure

## Packages

Each package uses only those below it. `./b style` compares both tables here with the `package.blood` files and with what the code uses, so change them together.

| Package | What it is | Uses |
|---|---|---|
| `apps/pixelbook` | Every part of the app on a page of its own | `client`, `replay`, `kit`, `brand`, `model`, `core`, `model.accounts`, `model.server`, `client.chrome`, `client.accounts`, `client.server`, `model.settings`, `model.files`, `client.settings`, `client.shortcuts`, `text`, `ui` |
| `apps/miso-ui` | Every control of the kit on one page | `replay`, `terminal`, `kit`, `brand`, `text`, `ui` |
| `pkg/client` | The window of the app and its parts | `kit`, `brand`, `model`, `core`, `model.accounts`, `client.chrome`, `model.settings`, `client.settings`, `client.shortcuts`, `client.server`, `ui` |
| `pkg/shortcuts` | Every shortcut of the app, and the lists that show them | `kit`, `ui` |
| `pkg/chrome` | What the screens draw alike, and the symbols for what the model names | `kit`, `brand`, `model`, `model.accounts`, `ui` |
| `pkg/replay` | The frame HUD, replays, captures, the picture check and the bench report | `kit`, `ui` |
| `pkg/brand` | The marks of companies and tools | `kit`, `ui` |
| `pkg/kit` | Our tokens and controls | `terminal`, `text`, `ui`, and `appkit` in tests |
| `pkg/desk` | All windows on one server: what each shows, and where each goes. No app uses it yet | `connection`, `live.accounts`, `protocol`, `model`, `core`, `model.accounts` |
| `pkg/connection` | The connection to the server, and a queue with a worker for each feature | `protocol`, `model`, `core`, `model.accounts` |
| `pkg/protocol` | The server's records, its stream of changes, and the transcript they make | `model`, `core`, `model.accounts` |
| `pkg/model` | State and rules, without drawing | `core`, `model.accounts` |
| `pkg/core` | The names that every feature shares: the server's IDs, and tickets for answers | nothing |
| `pkg/text` | Markdown and source highlighting, without drawing | nothing |
| `pkg/terminal` | What command-line programs write, and the screen of a terminal, without drawing | nothing |
| `pkg/shell` | Programs on a pseudo-terminal, as a service. No app uses it yet | nothing |
| `pkg/appkit` | AppKit's own colors and fonts, to hold the tokens against | nothing |
| `pkg/ui` | The engine: layout, text, input, motion, accessibility, the Metal renderer and the macOS host | `abi` |

A folder groups files, and a namespace can span folders. Inside a package a folder uses only those after it in this list. Tests may use any. `files` are those beside `package.blood`. The kit has a row for each folder, from top to bottom, so that new controls don't meet in one line.

| Package | Folders |
|---|---|
| `apps/pixelbook` | files, `gallery`, `catalog`, `examples`, `benchmarks`, `stress`, `samples`, `story` |
| `apps/miso-ui` | files, `window`, `page`, `sections`, `parts` |
| `pkg/client` | `demo`, `window`, `samples`, `sidebar`, `composer`, `changes`, `transcript`, `setup`, `workspace` |
| `pkg/kit` | `testing` |
| `pkg/kit` | `composer` |
| `pkg/kit` | `dock` |
| `pkg/kit` | `panes` |
| `pkg/kit` | `transcript` |
| `pkg/kit` | `diff` |
| `pkg/kit` | `markdown` |
| `pkg/kit` | `editor` |
| `pkg/kit` | `terminal` |
| `pkg/kit` | `navigation` |
| `pkg/kit` | `strip` |
| `pkg/kit` | `bars` |
| `pkg/kit` | `panels` |
| `pkg/kit` | `pages` |
| `pkg/kit` | `toolbar` |
| `pkg/kit` | `pickers` |
| `pkg/kit` | `commands` |
| `pkg/kit` | `overlays` |
| `pkg/kit` | `images` |
| `pkg/kit` | `tree` |
| `pkg/kit` | `table` |
| `pkg/kit` | `list` |
| `pkg/kit` | `charts` |
| `pkg/kit` | `display` |
| `pkg/kit` | `controls` |
| `pkg/kit` | `symbols` |
| `pkg/kit` | `scroll` |
| `pkg/kit` | `reorder` |
| `pkg/kit` | `cells` |
| `pkg/kit` | files |
| `pkg/connection` | `view`, `link`, `sync`, `service`, files |
| `pkg/model` | `samples`, `window`, `workspace`, `conversation`, `words` |

In the model each folder is also a namespace, such as `model.conversation` or `model.window`, so a name says which part it comes from:

| Namespace | Holds |
|---|---|
| `model.window` | `App`, what a window shows and what can be done in it |
| `model.workspace` | The directory of conversations, the sidebar's order and what the server last said |
| `model.conversation` | A conversation with its turns, draft, question and changes |
| `model.words` | Text helpers |
| `model.samples` | Data for the stories and tests |

In the kit a folder is a namespace too, such as `kit.composer` or `kit.list`. Only what is in `controls`, `display`, `overlays`, `pickers`, `symbols`, `toolbar` and beside `package.blood` is in `kit` itself.

## Who may use a name

- `pub`: another package uses it.
- `priv`: only its file uses it.
- Neither: other files of the package use it. The compiler takes that for public today, so nothing but this rule keeps other packages away from it.

`./b style` finds a function or constant without either that only its file mentions, and any name without either that another package names in full. It can't see a method called on a value.

## A part of the screen

Every part that keeps state has the same shape, from a menu in the kit to the whole window.

- `struct State` holds what it remembers. It has no handles and does no work of its own.
- `enum Msg` lists what can happen to it.
- `on(mut s, move m, mut cmds)` is the only place that changes the state. Timers, focus, scrolling and the clipboard go through `cmds`.
- `draw(s, p, …, mut v)` reads the state and builds the frame. `p` is the palette. It changes nothing.
- `enum Out`, returned by `on`, tells the owner what it can't do itself, such as opening Settings. The owner decides.

The owner joins a part with `v.scope(key, OwnerMsg.Part)` for drawing and `cmds.scope(OwnerMsg.Part)` for messages. What lies over the whole window, such as an open menu, is in a separate `draw_over`.

## Where new code goes

- A control or a token that two screens need: `pkg/kit`, with a section in Miso UI.
- What belongs to one feature: `features/NAME`, with its rules in `model`, its screens in `screens` and the server's side in `live`. Accounts, server access, settings and files are there. Their packages are called `model.accounts`, `client.accounts` and `live.accounts`.
- A screen or a part of the app that isn't there yet: `pkg/client`, with a story in Pixelbook.
- State and rules without drawing: `pkg/model`.
- A call into AppKit: a small `.m` file in the package that needs it, behind an `extern service`.
- A flag, a replay step or a number in the report: `pkg/replay`.
- Layout, text, input or rendering that every app needs: `pkg/ui`. It follows upstream, so keep changes there small.

In `client` a part's state is `State`, or has a name of its own where the window or another package holds it: `Accounts`, `Composer`, `Presenter` (the Settings window), `Settings`, `Sidebar` and `Window`. The shape is the same.

### A setting

1. Add a field to `Preferences` in `features/settings/model/preferences.blood`, and to `Saved` in `live/file.blood` there.
2. Give it a row in `pages.blood` in its `screens`, and a `Msg` in `settings.blood` that returns `Out.Prefer`.
3. Apply it in `Window.heed_settings` in `client/window/window.blood`, which runs whenever the workspace changed. The test "the window heeds every preference" fails until it knows the new one: check there that the window follows it.

### A transcript row

1. What the server or a sample says is a `Block` in `model/conversation/conversation.blood`. `transcript_plan.blood` beside it decides where the block goes in its turn.
2. `row_of` in `client/transcript/rows.blood` turns it into a `kit.transcript.Row`. Use one of the shapes there are, if one fits.
3. A new look is a `Shape` with a constructor in `kit/transcript/rows.blood`. The compiler then asks for its height in `layout.blood` and its drawing in `view.blood`. `Row.read` has a `_`, so give the row its text there yourself.

### A service

1. Write what can be asked and what comes back in `service.blood` in the feature's `model`.
2. Add its mock and its test layer to `samples` there, and its live layer to the feature's `live`, with a `connection.link.Line` for its jobs.
3. Run one contract on the live layer and on the mock. [SERVICES.md](SERVICES.md) says why, and which feature is next.

### A server command

1. Add it to `Command` in `connection/sync/method.blood`, with the server's method and grant.
2. Build its body in `connection/sync/writes.blood`, with `Api.prepare`, and test the bytes in `writes_tests.blood`.
3. What a person asks for is a `RequestAction` or a `SidebarEdit` in `model/workspace`. `connection/view/requests.blood` checks a `RequestAction` against what that person saw and makes a `Job` of it, which `connection/link/jobs.blood` runs.

### A host function

1. Declare it in `WindowHost` in `ui/host/abi.blood`, with its C name, and write it in `ui/mac/shell_mac.m` or an `.inc` beside it.
2. Run `./b headers`, and add the C name to `all_blood_ui_syms` in `ui/window_host_tests.blood`, in the order of `WindowHost`.
3. What only one package needs is no host function: that package has a `.m` file and an `extern service` of its own.

### A symbol

Add it to `Symbol` and `Symbol.info` in `kit/symbols/symbol.blood`. `swift scripts/symbol-width.swift chevron.up` prints the width that `info` wants.

Tests sit beside the code as `*_tests.blood`. A few short ones stand at the end of the file they test instead. They are in the namespace of the code they test. In `kit` itself, whose folders share one namespace, a test file has its own, named after the file: `kit.forms_tests`. They run a real `ui.Scene` and find things by key or by accessible name. `kit.testing.Desk` opens a page in a window that nobody sees, and clicks, types and waits in it.
