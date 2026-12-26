# Structure

## The folders

What belongs to one app is in that app’s folder. What several apps share, or what is general by nature, is a package in `pkg`.

| Folder | What it is |
|---|---|
| `apps/chat` | Miso’s chat with agents. It has no main of its own yet: its parts run in Pixelbook, its gallery |
| `apps/code` | Miso Code |
| `apps/file-explorer` | The File Explorer |
| `apps/git` | Miso Git |
| `apps/pixelbook` | The gallery of the chat, which may use the chat’s packages |
| `apps/miso-ui` | The gallery of the kit |
| `apps/file-trial` | Trials of the File Explorer’s work with files, which may use its packages |
| `pkg` | What two or more apps use |

A package in the folder of an app is for that app alone. When a second one needs it, move it to `pkg`, or only its general part. `./b style` checks both. The few exceptions are in `GALLERIES` and `ALONE` in `scripts/style.py`.

## Find it

| You look for | It is in |
|---|---|
| One feature of the chat: accounts, server access, settings, files, the sidebar, places, decisions, changes | `apps/chat/NAME` |
| What every app does with settings | `pkg/settings`, and `pkg/settings/files` for the disk |
| The files of a project, for Miso Code | `apps/code/project` |
| Messages that aren’t sent yet | `apps/chat/drafts` |
| The composer, sending a message, stopping a turn | `apps/chat/sending` |
| What the galleries show instead of a server | `apps/chat/samples`, and `samples` in each feature |
| The files of the whole Mac, for the File Explorer | `apps/file-explorer/browser`, and `apps/file-explorer/outside` for Quick Look, the clipboard, sharing and drags out, which `apps/file-explorer/drags` does on the Mac. `apps/file-explorer/views` remembers how each folder is shown |
| Branches, commits and changes of a git repository | `apps/git/repository` |
| Conversations | `apps/chat/conversation`. The window around them is `apps/chat/window`, and what it draws is in `screens` there |
| A control, a color, a font size | `pkg/kit` |
| The queue between a window and its worker | `pkg/worker`, and `pkg/core` for the tickets of answers |
| The guard before an app that is tried out gets to real files | `pkg/trial` |
| Files that only this user can read | `pkg/private_files` |
| What several screens draw alike | `apps/chat/chrome` |
| A shortcut | `apps/chat/shortcuts` |
| How the app talks to the server | `apps/chat/connection`, and `apps/chat/protocol` for what the server sends |
| Which window shows which project and account | `apps/chat/desk` |
| A page of the gallery | `apps/pixelbook/examples`, and the group in `apps/miso-ui/sections` for the kit |
| Layout, text, input, Metal, the Mac's window | `pkg/ui` |

A feature is one folder with up to three small packages:

| Folder | Package | Holds |
|---|---|---|
| `apps/chat/accounts` | `chat.accounts` | State, rules, the service, and samples of it for galleries and tests |
| `apps/chat/accounts/screens` | `chat.accounts.screens` | What is drawn |
| `apps/chat/accounts/live` | `chat.accounts.live` | The layer that does the real work |

A feature has a `live` only when that has a worker or system calls of its own. Five features of the chat only follow the connection to the server, so their layers are in `apps/chat/desk`, and `Links` there holds them.

`./b style` checks that a model uses only models, that screens never use a live package, and that no packages go in a circle.

**The name of a package is its path** without `apps` or `pkg`, with a dot for each `/` and `_` for `-`: `apps/file-explorer/browser/live` is `file_explorer.browser.live`, and `pkg/settings/files` is `settings.files`. So a name says where to look. `./b style` checks that too.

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
- **A feature:** a folder in its app’s folder, a line in `workspace.blood` and, for the chat, a story in Pixelbook. [SERVICES.md](SERVICES.md) has the pattern.
- **A flag, a replay step or a number in the report:** `pkg/replay`.
- **What every app needs** of layout, text, input or rendering: `pkg/ui`. It follows upstream, so keep changes there small.

### A setting

In Miso Code: an entry in `entries()` in `apps/code/settings/settings.blood`, and the line that reads it with `s.settings.is_on`, `number` or `word`. The Settings window, its search, the settings file and its checks come from the entry, and `code --settings` prints all of them. A setting that could make something run gets `runs: true`, so that a project can't choose it. A new command gets its row on the page with the keyboard shortcuts by itself.

In the chat, with the same `settings.Settings` below:

1. Add a field to `Preferences` in `apps/chat/settings/preferences.blood`, with its entry there.
2. Give it a row in `apps/chat/settings/screens/pages.blood`, and a `Msg` in `settings.blood` beside it that returns `Out.Prefer`.
3. Apply it in `Window.heed_settings` in `chat/window/screens/window.blood`. The test "the window heeds every preference" fails until it knows the new one.

### A service

In the feature's folder:

1. `service.blood`: what can be asked, and what comes back.
2. `samples`: the mock, and one contract that every working layer has to keep.
3. `live`: the layer, if it has work of its own, with a `worker.Line` for its jobs and a worker that does them. `apps/file-explorer/views/live` is the shortest one.

### A transcript row

1. What the server or a sample says is a `Block` in `apps/chat/conversation/conversation.blood`. `transcript_plan.blood` beside it decides where the block goes in its turn.
2. `row_of` in `apps/chat/conversation/screens/rows.blood` turns it into a `kit.transcript.Row`. Use one of the shapes there are, if one fits.
3. A new look is a `Shape` with a constructor in `kit/transcript/rows/rows.blood`. The compiler then asks for its height in `layout.blood` and its drawing in `view.blood`. `Row.read` has a `_`, so give the row its text there yourself.

### A server command

1. Add it to `Command` in `connection/sync/method.blood`, with the server's method and grant.
2. Build its body in `connection/sync/writes.blood`, with `Api.prepare`, and test the bytes in `writes_tests.blood`.
3. What a person asks for is a call of the feature’s service. Its live layer checks it against the last snapshot and makes a `Job` of it, which `connection/link/jobs.blood` runs. `apps/chat/desk/sending` shows both.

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

A package uses only those below it, and a folder in a package only those after it. `files` are those beside `package.blood`, and those in a folder that has no namespace of its own and no place in the table. The kit has a row for each folder, from top to bottom. `./b style` compares both tables with the code, so change them together.

| Package | What it is | Uses |
|---|---|---|
| `apps/file-explorer` | The File Explorer: a window with a file browser in each tab | `core`, `file_explorer.browser.screens`, `block`, `replay`, `kit`, `file_explorer.pictures`, `file_explorer.browser.live`, `file_explorer.outside.live`, `file_explorer.drags`, `file_explorer.views.live`, `file_explorer.browser`, `file_explorer.outside`, `file_explorer.views`, `disk`, `trial`, `worker`, `ui` |
| `apps/file-trial` | Does a list of jobs with the files of a throwaway folder, for `./b crash-trials` | `file_explorer.browser.live`, `file_explorer.browser`, `disk`, `worker`, `core` |
| `apps/pixelbook` | Every part of the app on a page of its own | `chat.window.screens`, `replay`, `kit`, `chat.window`, `chat.conversation`, `chat.ids`, `chat.decisions`, `chat.drafts`, `chat.sidebar`, `chat.accounts`, `chat.server`, `chat.chrome`, `chat.changes.screens`, `chat.conversation.screens`, `chat.accounts.screens`, `chat.server.screens`, `chat.settings`, `chat.files`, `chat.settings.screens`, `chat.sidebar.screens`, `chat.sending.screens`, `chat.samples`, `chat.shortcuts`, `text`, `ui` |
| `apps/code` | Miso Code, an editor for the files of one folder | `replay`, `kit`, `code.project.live`, `code.definitions.live`, `settings.files`, `code.project`, `code.definitions`, `settings`, `disk`, `worker`, `text`, `core`, `ui`, `tree_icons`, `interface_icons` |
| `apps/git` | Miso Git, a window on a git repository with Lazygit's panels and keys | `git.repository.screens`, `block`, `replay`, `kit`, `git.repository`, `ui` |
| `apps/miso-ui` | Every control of the kit on one page | `replay`, `terminal`, `kit`, `brand`, `tree_icons`, `file_icons`, `text`, `ui` |
| `apps/chat/samples` | Windows on sample data, for the galleries and for tests | `kit`, `chat.window.screens`, `chat.window`, `chat.conversation`, `chat.ids`, `chat.accounts`, `chat.decisions`, `chat.drafts`, `chat.sending`, `chat.places`, `chat.sidebar`, `wording`, `ui` |
| `apps/chat/window/screens` | The window of the app and its parts | `kit`, `brand`, `chat.window`, `chat.conversation`, `chat.ids`, `chat.drafts`, `chat.accounts`, `chat.chrome`, `chat.changes.screens`, `chat.conversation.screens`, `chat.settings`, `chat.settings.screens`, `chat.sidebar.screens`, `chat.sending.screens`, `chat.shortcuts`, `ui`, and `chat.samples` and `chat.server.screens` in tests |
| `apps/chat/shortcuts` | Every shortcut of the app, and the lists that show them | `kit`, `ui` |
| `apps/chat/chrome` | What the screens draw alike, and the symbols for what the model names | `kit`, `brand`, `chat.conversation`, `chat.accounts`, `chat.sidebar`, `ui` |
| `pkg/replay` | The frame HUD, replays, captures, the picture check and the bench report | `kit`, `ui` |
| `pkg/brand` | The marks of companies and tools | `kit`, `ui` |
| `pkg/tree_icons` | An icon in one or two colors for each kind of file, from Pierre's set, for trees and tabs | `kit` |
| `pkg/file_icons` | An icon in many colors for each kind of file and folder, from Material Icon Theme | `kit` |
| `pkg/interface_icons` | Pierre's icons in place of SF Symbols, for an app that asks for them, and a few symbols of our own | `kit` and `ui` in tests |
| `apps/file-explorer/pictures` | The icon and the thumbnail of a file, from macOS or as samples | `ui` |
| `apps/file-explorer/drags` | Drags of files out of a window of the Mac | `core`, `file_explorer.outside`, `ui` |
| `pkg/block` | What a tool that fills a pane says to the app around it: its name, commands, toolbar and wishes | `kit`, `ui` |
| `pkg/kit` | Our tokens and controls | `terminal`, `text`, `ui`, and `appkit` in tests |
| `apps/chat/desk` | All windows on one server: what each shows, where each goes, and the services that follow the connection. No app uses it yet | `chat.decisions`, `chat.conversation`, `chat.changes`, `chat.connection`, `chat.accounts.live`, `chat.drafts.live`, `chat.places.live`, `chat.protocol`, `chat.window`, `core`, `chat.ids`, `chat.drafts`, `chat.places`, `chat.sidebar`, `wording`, `chat.accounts`, `chat.sending`, and `worker` and `private_files` in tests |
| `apps/chat/connection` | The connection to the server | `worker`, `private_files`, `chat.protocol`, `chat.window`, `core`, `chat.ids`, `chat.decisions`, `chat.drafts`, `chat.sidebar`, `wording`, `chat.accounts` |
| `apps/chat/protocol` | The server's records, its stream of changes, and the transcript they make | `chat.conversation`, `chat.ids`, `chat.decisions`, `chat.drafts`, `wording`, `chat.accounts` |
| `apps/chat/window` | The state behind one window, its rules, and what it still wants done, without drawing | `chat.settings`, `chat.ids`, `chat.conversation`, `chat.changes`, `chat.decisions`, `chat.drafts`, `chat.sending`, `chat.places`, `chat.sidebar`, `wording`, `chat.accounts` |
| `pkg/settings/files` | The files with settings on this Mac's disk | `worker`, `private_files`, `core`, `disk`, `settings` |
| `pkg/settings` | The settings of an app: what can be set, what holds, and the service that keeps the files | `core` |
| `pkg/disk` | Moving files without taking the place of others, and the Trash | nothing |
| `pkg/wording` | Small text rules that several models share | nothing |
| `apps/chat/ids` | The server's IDs | nothing |
| `pkg/worker` | A queue to a worker in the background, and what comes back from it | nothing |
| `pkg/trial` | Which folders an app may use while someone tries it out: throwaway ones, and never a real home | nothing |
| `pkg/private_files` | Files of an app that only this user can read or change | nothing |
| `pkg/core` | Tickets, which bring the answer of a service back to what asked | nothing |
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
| `apps/chat/samples` | `demo`, files |
| `apps/chat/window/screens` | files, `setup` |
| `pkg/settings` | `samples`, files |
| `pkg/text` | `markdown`, files, `code` |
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
| `apps/chat/desk` | files, `changes`, `conversation`, `decisions`, `sending`, `sidebar` |
| `apps/chat/connection` | `view`, `link`, `sync`, `service`, files |
| `apps/chat/window` | `samples`, files, `workspace` |

In `apps/chat/window` and `pkg/kit` a folder is a namespace too, such as `chat.window.workspace` or `kit.list`. Only what is in `controls`, `display`, `overlays`, `pickers`, `symbols`, `toolbar` and beside `package.blood` is in `kit` itself.
