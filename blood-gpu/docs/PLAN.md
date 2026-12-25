# Plan and rules

## Layers, back to front

1. Sidebar and inspector materials: `v.pane(…, .Sidebar, …)`. macOS draws them. Content over them has no background.
2. The Metal view with nearly everything.
3. Liquid Glass: `v.glass_panel(…)`. macOS draws the glass from the live pixels under it.
4. The overlay Metal layer: everything with `overlay: true`, which includes what sits on glass.

`Window.present` places native panes in the same transaction as the frame (`pkg/ui/native.blood`, `pkg/ui/mac/native_mac.inc`). Panes never take input; Metal does. A window with panes shows its pixels as plain layer contents (`pkg/ui/mac/layer_ring_mac.inc`), because a Metal drawable appears one frame after the glass. Everything with `overlay: true` is above all glass, so one panel can't cover the words on another. A panel that opens and closes is a `v.glass_shown(…)`, which fades and stays part of the layout while it does. `scripts/pane-motion.swift` measures glass against Metal in `build/pixelbook --probe --tour`.

## Rules

- Match the Swift app at rest: same metrics, colors, type and wording. Be bolder in motion.
- Every animation is a spring that can be interrupted and keeps its velocity. Reduce Motion replaces movement with a fade.
- Colors, sizes and springs come from `pkg/kit`. A view never invents a number that a token has.
- An idle window draws nothing.
- Every control works by keyboard, has a name for VoiceOver, and shows focus only for the keyboard.
- Native means menus, dialogs, materials and glass. Never embed an AppKit control.

## Where things live

| Folder | What |
|---|---|
| `pkg/ui` | The engine: layout, text, input, motion, accessibility, the Metal renderer and the macOS host |
| `pkg/kit` | Our tokens and controls |
| `apps/pixelbook/pages` | One file per page |
| `pkg/model`, `pkg/live`, `pkg/text` | State, the server connection, Markdown. No drawing |

## Checking

`./b check`, `./b test PACKAGE`. To see a page as the screen shows it, native glass included, run `build/pixelbook --page NAME` and then `scripts/shot.sh PID out.png`. Set `LIL_BACKGROUND=1` first and the window opens behind everything without taking the keyboard.
