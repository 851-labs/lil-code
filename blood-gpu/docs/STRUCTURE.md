# Structure

## Packages

Each package uses only those below it. `./b style` compares both tables here with the `package.blood` files and with what the code uses, so change them together.

| Package | What it is | Uses |
|---|---|---|
| `apps/pixelbook` | Every part of the app on a page of its own | `client`, `replay`, `kit`, `brand`, `model`, `text`, `ui` |
| `apps/miso-ui` | Every control of the kit on one page | `replay`, `kit`, `brand`, `ui` |
| `pkg/client` | The window of the app and its parts | `kit`, `brand`, `model`, `ui` |
| `pkg/replay` | The frame HUD, replays, captures and the bench report | `kit`, `ui` |
| `pkg/brand` | The marks of companies and tools | `kit`, `ui` |
| `pkg/kit` | Our tokens and controls | `text`, `ui`, and `appkit` in tests |
| `pkg/live` | The server connection. No app uses it yet | `model` |
| `pkg/model` | State and rules, without drawing | nothing |
| `pkg/text` | Markdown and source highlighting, without drawing | nothing |
| `pkg/appkit` | AppKit's own colors and fonts, to hold the tokens against | nothing |
| `pkg/ui` | The engine: layout, text, input, motion, accessibility, the Metal renderer and the macOS host | `abi` |

A folder groups files, and a namespace can span folders. Inside a package a folder uses only those after it in this list. Tests may use any. `files` are those beside `package.blood`.

| Package | Folders |
|---|---|
| `apps/pixelbook` | files, `gallery`, `catalog`, `examples`, `benchmarks`, `stress`, `samples`, `story` |
| `apps/miso-ui` | files, `window`, `page`, `sections`, `parts` |
| `pkg/client` | `demo`, `window`, `samples`, `settings`, `accounts`, `access`, `sidebar`, `composer`, `changes`, `transcript`, `setup`, `workspace`, `shortcuts`, `symbols`, `chrome` |
| `pkg/kit` | `testing`, `composer`, `panes`, `transcript`, `navigation`, `toolbar`, `overlays`, `images`, `controls`, `symbols`, `scroll`, files |
| `pkg/live` | `desk`, `link`, `accounts`, `sync`, `service`, files |
| `pkg/model` | `samples`, `window`, `workspace`, `server`, `conversation`, `accounts`, `words`, files |

In the model each folder is also a namespace, such as `model.conversation` or `model.window`, so a name says which part it comes from:

| Namespace | Holds |
|---|---|
| `model` | The server's IDs, which every part may use |
| `model.window` | `App`, what a window shows and what can be done in it |
| `model.workspace` | The directory of conversations, the sidebar's order and what the server last said |
| `model.server` | What a server allows, and the requests to it |
| `model.conversation` | A conversation with its turns, draft, question and changes |
| `model.accounts` | Accounts, their providers and tools |
| `model.words` | Text helpers |
| `model.samples` | Data for the stories and tests |

In the kit these folders are namespaces: `kit.composer`, `kit.images`, `kit.navigation`, `kit.panes`, `kit.scroll`, `kit.testing` and `kit.transcript`. What is in `controls`, `overlays`, `symbols`, `toolbar` and beside `package.blood` is in `kit` itself.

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
- A screen or a part of the app: `pkg/client`, with a story in Pixelbook.
- State and rules without drawing: `pkg/model`.
- A call into AppKit: a small `.m` file in the package that needs it, behind an `extern service`.
- A flag, a replay step or a number in the report: `pkg/replay`.
- Layout, text, input or rendering that every app needs: `pkg/ui`. It follows upstream, so keep changes there small.

Tests sit beside the code as `*_tests.blood`. A few short ones stand at the end of the file they test instead. They are in the namespace of the code they test. In `kit` itself, whose folders share one namespace, a test file has its own, named after the file: `kit.forms_tests`. They run a real `ui.Scene` and find things by key or by accessible name. `kit.testing.Desk` opens a page in a window that nobody sees, and clicks, types and waits in it.
