# Structure

## Find it

| You look for | It is in |
|---|---|
| One feature: accounts, server access, settings, files, the sidebar, places, decisions, changes | `features/NAME` |
| Messages that aren’t sent yet | `features/drafts` |
| The composer, sending a message, stopping a turn | `features/sending` |
| What the galleries show instead of a server | `pkg/samples`, and `samples` in each feature’s `model` |
| The files of the whole Mac, for the File Explorer | `features/browser`, and `features/outside` for Quick Look, the clipboard, sharing and drags out, which `pkg/file_drags` does on the Mac. `features/views` remembers how each folder is shown |
| Branches, commits and changes of a git repository | `features/git` |
| Conversations | `features/conversation`. The window around them is in `pkg/client`, and its state in `pkg/model` |
| A control, a color, a font size | `pkg/kit` |
| What several screens draw alike | `pkg/chrome` |
| A shortcut | `pkg/shortcuts` |
| How the app talks to the server | `pkg/connection`, and `pkg/protocol` for what the server sends |
| Which window shows which project and account | `pkg/desk` |
| A page of the gallery | `apps/pixelbook/examples`, and `apps/miso-ui/sections` for the kit |
| Layout, text, input, Metal, the Mac's window | `pkg/ui` |

A feature is one folder with up to three small packages:

| Folder | Package | Holds |
|---|---|---|
| `features/accounts/model` | `model.accounts` | State, rules, the service, and samples of it for galleries and tests |
| `features/accounts/screens` | `client.accounts` | What is drawn |
| `features/accounts/live` | `live.accounts` | The layer that does the real work |

`./b style` checks that a model uses only models, that screens never use a live package, and that no packages go in a circle.

## A part of the screen

Every part that keeps state has the same shape, from a menu in the kit to the whole window.

- `struct State` holds what it remembers. It has no handles and does no work of its own.
- `enum Msg` lists what can happen to it.
- `on(mut s, move m, mut cmds)` is the only place that changes the state. Timers, focus, scrolling and the clipboard go through `cmds`.
- `draw(s, p, …, mut v)` reads the state and builds the frame. `p` is the palette. It changes nothing.
- `enum Out`, returned by `on`, tells the owner what it can't do itself, such as opening Settings. The owner decides.

The owner joins a part with `v.scope(key, OwnerMsg.Part)` for drawing and `cmds.scope(OwnerMsg.Part)` for messages. What lies over the whole window, such as an open menu, is in a separate `draw_over`.

## Add something

- **A control or a token** that two screens need: `pkg/kit`, with a section in Miso UI.
- **A feature:** a folder in `features`, a line in `workspace.blood` and a story in Pixelbook. [SERVICES.md](SERVICES.md) has the pattern.
- **A flag, a replay step or a number in the report:** `pkg/replay`.
- **What every app needs** of layout, text, input or rendering: `pkg/ui`. It follows upstream, so keep changes there small.

### A setting

In Miso Code: an entry in `entries()` in `apps/code/settings.blood`, and the line that reads it with `s.settings.is_on`, `number` or `word`. The Settings window, its search, the settings file and its checks come from the entry, and `code --settings` prints all of them. A setting that could make something run gets `runs: true`, so that a project can't choose it. A new command gets its row on the page with the keyboard shortcuts by itself.

In the chat, with the same `model.settings.Settings` below:

1. Add a field to `Preferences` in `features/settings/model/preferences.blood`, with its entry there.
2. Give it a row in `features/settings/screens/pages.blood`, and a `Msg` in `settings.blood` beside it that returns `Out.Prefer`.
3. Apply it in `Window.heed_settings` in `client/window/window.blood`. The test "the window heeds every preference" fails until it knows the new one.

### A service

In the feature's folder:

1. `model/service.blood`: what can be asked, and what comes back.
2. `model/samples`: the mock, and one contract that every working layer has to keep.
3. `live`: the layer, with a `connection.link.Line` for its jobs and a worker that does them. `features/settings/live` is the shortest one.

### A transcript row

1. What the server or a sample says is a `Block` in `features/conversation/model/conversation.blood`. `transcript_plan.blood` beside it decides where the block goes in its turn.
2. `row_of` in `features/conversation/screens/rows.blood` turns it into a `kit.transcript.Row`. Use one of the shapes there are, if one fits.
3. A new look is a `Shape` with a constructor in `kit/transcript/rows.blood`. The compiler then asks for its height in `layout.blood` and its drawing in `view.blood`. `Row.read` has a `_`, so give the row its text there yourself.

### A server command

1. Add it to `Command` in `connection/sync/method.blood`, with the server's method and grant.
2. Build its body in `connection/sync/writes.blood`, with `Api.prepare`, and test the bytes in `writes_tests.blood`.
3. What a person asks for is a call of the feature’s service. Its live layer checks it against the last snapshot and makes a `Job` of it, which `connection/link/jobs.blood` runs. `features/sending/live` shows both.

### A host function

1. Declare it in `WindowHost` in `ui/host/abi.blood`, with its C name, and write it in `ui/mac/shell_mac.m` or an `.inc` beside it.
2. Run `./b headers`, and add the C name to `all_blood_ui_syms` in `ui/window_host_tests.blood`, in the order of `WindowHost`.
3. What only one package needs is no host function: that package has a `.m` file and an `extern service` of its own.

### A symbol

Add it to `Symbol` and `Symbol.info` in `kit/symbols/symbol.blood`. `swift scripts/symbol-width.swift chevron.up` prints the width that `info` wants.

## Who may use a name

- `pub`: another package uses it.
- `priv`: only its file uses it.
- Neither: other files of the package use it. The compiler takes that for public today, so nothing but this rule keeps other packages away from it.

`./b style` finds a function or constant without either that only its file mentions, and any name without either that another package names in full. It can't see a method called on a value.

## Tests

Tests sit beside the code as `*_tests.blood`. A few short ones stand at the end of the file they test instead. They are in the namespace of the code they test. In `kit` itself, whose folders share one namespace, a test file has its own, named after the file: `kit.forms_tests`. They run a real `ui.Scene` and find things by key or by accessible name. `kit.testing.Desk` opens a page in a window that nobody sees, and clicks, types and waits in it.

## The packages

A package uses only those below it, and a folder in a package only those after it. `files` are those beside `package.blood`. The kit has a row for each folder, from top to bottom. `./b style` compares both tables with the code, so change them together.

| Package | What it is | Uses |
|---|---|---|
| `apps/file-explorer` | The File Explorer: a window with a file browser in each tab | `client.browser`, `block`, `replay`, `kit`, `file_pictures`, `live.browser`, `live.outside`, `file_drags`, `live.views`, `model.browser`, `model.outside`, `model.views`, `disk`, `connection`, `ui` |
| `apps/file-trial` | Does a list of jobs with the files of a throwaway folder, for `./b crash-trials` | `live.browser`, `model.browser`, `disk`, `connection`, `core` |
| `apps/pixelbook` | Every part of the app on a page of its own | `client`, `replay`, `kit`, `model`, `model.conversation`, `core`, `model.decisions`, `model.drafts`, `model.sidebar`, `model.accounts`, `model.server`, `client.chrome`, `client.changes`, `client.transcript`, `client.accounts`, `client.server`, `model.settings`, `model.files`, `client.settings`, `client.sidebar`, `client.composer`, `client.samples`, `client.workspace`, `client.shortcuts`, `text`, `ui` |
| `apps/code` | Miso Code, an editor for the files of one folder | `replay`, `kit`, `live.project`, `live.settings`, `model.project`, `model.settings`, `disk`, `connection`, `text`, `core`, `ui`, `tree_icons`, `interface_icons` |
| `apps/git` | Miso Git, a window on a git repository with Lazygit's panels and keys | `client.git`, `block`, `replay`, `kit`, `model.git`, `ui` |
| `apps/miso-ui` | Every control of the kit on one page | `replay`, `terminal`, `kit`, `brand`, `tree_icons`, `file_icons`, `text`, `ui` |
| `pkg/client` | The window of the app and its parts | `kit`, `brand`, `model`, `model.conversation`, `core`, `model.drafts`, `model.accounts`, `client.chrome`, `client.changes`, `client.transcript`, `model.settings`, `client.settings`, `client.sidebar`, `client.composer`, `client.samples`, `client.workspace`, `client.shortcuts`, `client.server`, `ui` |
| `pkg/samples` | Windows on sample data, for the galleries and for tests | `client.workspace`, `model`, `model.conversation`, `core`, `model.accounts`, `model.decisions`, `model.drafts`, `model.sending`, `model.places`, `model.sidebar`, `model.words`, `ui` |
| `pkg/workspace` | The state behind one window, and what it still wants done | `model`, `core`, `model.sidebar`, `model.settings` |
| `pkg/shortcuts` | Every shortcut of the app, and the lists that show them | `kit`, `ui` |
| `pkg/chrome` | What the screens draw alike, and the symbols for what the model names | `kit`, `brand`, `model.conversation`, `model.accounts`, `model.sidebar`, `ui` |
| `pkg/replay` | The frame HUD, replays, captures, the picture check and the bench report | `kit`, `ui` |
| `pkg/brand` | The marks of companies and tools | `kit`, `ui` |
| `pkg/tree_icons` | An icon in one or two colors for each kind of file, from Pierre's set, for trees and tabs | `kit` |
| `pkg/file_icons` | An icon in many colors for each kind of file and folder, from Material Icon Theme | `kit` |
| `pkg/interface_icons` | Pierre's icons in place of SF Symbols, for an app that asks for them, and a few symbols of our own | `kit` and `ui` in tests |
| `pkg/file_pictures` | The icon and the thumbnail of a file, from macOS or as samples | `ui` |
| `pkg/file_drags` | Drags of files out of a window of the Mac | `core`, `model.outside`, `ui` |
| `pkg/block` | What a tool that fills a pane says to the app around it: its name, commands, toolbar and wishes | `kit`, `ui` |
| `pkg/kit` | Our tokens and controls | `terminal`, `text`, `ui`, and `appkit` in tests |
| `pkg/desk` | All windows on one server: what each shows, and where each goes. No app uses it yet | `connection`, `live.accounts`, `live.drafts`, `live.places`, `protocol`, `model`, `core`, `model.drafts`, `model.places`, `model.sidebar`, `model.words`, `model.accounts`, and `live.sending` and `model.sending` in tests |
| `pkg/connection` | The connection to the server, and a queue with a worker for each feature | `protocol`, `model`, `core`, `model.decisions`, `model.drafts`, `model.sidebar`, `model.words`, `model.accounts` |
| `pkg/protocol` | The server's records, its stream of changes, and the transcript they make | `model.conversation`, `core`, `model.decisions`, `model.drafts`, `model.words`, `model.accounts` |
| `pkg/model` | State and rules, without drawing | `core`, `model.conversation`, `model.changes`, `model.decisions`, `model.drafts`, `model.sending`, `model.places`, `model.sidebar`, `model.words`, `model.accounts` |
| `pkg/disk` | Moving files without taking the place of others, and the Trash | nothing |
| `pkg/words` | Small text rules that several models share | nothing |
| `pkg/core` | The names that every feature shares: the server's IDs, and tickets for answers | nothing |
| `pkg/text` | Markdown and source highlighting, without drawing | nothing |
| `pkg/terminal` | What command-line programs write, and the screen of a terminal, without drawing | nothing |
| `pkg/shell` | Programs on a pseudo-terminal, as a service. No app uses it yet | nothing |
| `pkg/appkit` | AppKit's own colors and fonts, to hold the tokens against | nothing |
| `pkg/ui` | The engine: layout, text, input, motion, accessibility, the Metal renderer and the macOS host | `abi` |

| Package | Folders |
|---|---|
| `apps/pixelbook` | files, `gallery`, `catalog`, `examples`, `benchmarks`, `stress`, `samples`, `story` |
| `apps/code` | files |
| `apps/file-explorer` | files |
| `apps/file-trial` | files |
| `apps/git` | files |
| `apps/miso-ui` | files, `window`, `page`, `sections`, `parts` |
| `pkg/client` | `demo`, `window`, `setup` |
| `pkg/kit` | `testing` |
| `pkg/kit` | `composer` |
| `pkg/kit` | `dock` |
| `pkg/kit` | `panes` |
| `pkg/kit` | `transcript` |
| `pkg/kit` | `diff` |
| `pkg/kit` | `markdown` |
| `pkg/kit` | `vim` |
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
| `pkg/kit` | `viewer` |
| `pkg/kit` | `images` |
| `pkg/kit` | `gallery` |
| `pkg/kit` | `columns` |
| `pkg/kit` | `grid` |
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
| `pkg/model` | `samples`, `window`, `workspace` |

In `pkg/model` and `pkg/kit` a folder is a namespace too, such as `model.window` or `kit.list`. Only what is in `controls`, `display`, `overlays`, `pickers`, `symbols`, `toolbar` and beside `package.blood` is in `kit` itself.
