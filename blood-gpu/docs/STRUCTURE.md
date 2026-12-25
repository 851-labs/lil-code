# Structure

## Packages

Each package uses only those below it.

| Package | Uses |
|---|---|
| `apps/pixelbook` | `client`, `replay`, `kit`, `brand`, `model`, `text`, `ui` |
| `apps/miso-ui` | `replay`, `kit`, `brand`, `ui` |
| `pkg/client` | `kit`, `brand`, `model`, `text`, `ui` |
| `pkg/replay`, `pkg/brand` | `kit`, `ui` |
| `pkg/kit` | `text`, `ui`, and `appkit` in its tests |
| `pkg/live` | `model`. No app uses it yet. |
| `pkg/model` | `text` |
| `pkg/appkit` | nothing. It holds AppKit's own colors and fonts up to the tests. |
| `pkg/ui` | `abi` |

A folder groups files, and a namespace can span folders. Inside a package, a folder should use only the folders below it too: in Miso UI that is `window`, `page`, `sections`, `parts`; in the model `samples`, `window`, `workspace`, `server`, `conversation`, `accounts`, `words` (its tests may use the samples); in Pixelbook `gallery`, `catalog`, `examples`, `benchmarks`, `stress`, `story`.

In the model each folder is also a namespace, such as `model.conversation` or `model.window`, so a name says which part it comes from:

| Namespace | Holds |
|---|---|
| `model.window` | `App`, what a window shows and what can be done in it |
| `model.workspace` | The directory of conversations, the sidebar's order and what the server last said |
| `model.server` | What a server allows, and the requests to it |
| `model.conversation` | A conversation with its turns, draft, question and changes |
| `model.accounts` | Accounts, their providers and tools |
| `model.words` | Text helpers |
| `model.samples` | Data for the stories and tests |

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

Tests sit beside the code as `*_tests.blood`. They run a real `ui.Scene` and find things by key or by accessible name.
