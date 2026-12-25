# Plan and rules

## Layers, back to front

1. Sidebar and inspector materials: `v.pane(…, .Sidebar, …)`. macOS draws them. Content over them has no background.
2. The Metal view with nearly everything.
3. Liquid Glass: `v.glass_panel(…)`. macOS draws the glass from the live pixels under it.
4. The overlay Metal layer: everything with `overlay: true`, which includes what sits on glass.

`Window.present` places native panes in the same transaction as the frame (`pkg/ui/native.blood`, `pkg/ui/mac/native_mac.inc`). Panes never take input; Metal does. A window with panes shows its pixels as plain layer contents (`pkg/ui/mac/layer_ring_mac.inc`), because a Metal drawable appears one frame after the glass. Everything with `overlay: true` is above all glass, so one panel can't cover the words on another. A panel that opens and closes is a `v.glass_shown(…)`, which fades and stays part of the layout while it does. `scripts/pane-motion.swift` measures glass against Metal in `build/playground --probe --tour`.

## Rules

- Match the Swift app at rest: same metrics, colors, type and wording. Be bolder in motion.
- Every animation is a spring that can be interrupted and keeps its velocity. Reduce Motion replaces movement with a fade.
- Colors, sizes and springs come from `pkg/kit`. A view never invents a number that a token has.
- An idle window draws nothing. The one exception is the caret, which draws a few frames for each blink.
- One selection at a time, in lists as in text. A switch to another thread changes everything at once, without a fade between two threads.
- What scrolls under a toolbar gets the soft edge of `kit.scroll`, and what is on the toolbar is on the overlay.
- What belongs to the trailing edge is measured from there, so it doesn't lag when a pane moves.
- Every control works by keyboard, has a name for VoiceOver, and shows focus only for the keyboard.
- Native means menus, dialogs, materials and glass. Never embed an AppKit control.

## Where things live

| Folder | What |
|---|---|
| `pkg/ui` | The engine: layout, text, input, motion, accessibility, the Metal renderer and the macOS host |
| `pkg/kit` | Our tokens and controls |
| `apps/playground/pages` | One file per page |
| `pkg/model`, `pkg/live`, `pkg/text` | State, the server connection, Markdown. No drawing |

## The Morph window

- The widths follow the Swift app. The conversation keeps 478 points beside the sidebar and 460 alone. The inspector shrinks to 280 first, then the sidebar goes. Opening one of the two in a narrow window closes the other.
- Each thread has its own draft with its selection and undo steps, and so does the next new thread.
- The sidebar is one stop for Tab. The arrow keys, Home, End, Page Up and Page Down walk it and open threads on the way, Left and Right fold, and typing finds a thread by its title. Return goes to the composer.
- The menu bar is the page's own while it shows. Shortcuts belong there; the page repeats the ones that replays need.

## Known limits

- It has only been run on macOS 27, on Apple silicon. The look without glass is the fallback, forced on the same Mac.
- Morph has no Back and Forward, no renaming and no real command palette: Command-K opens a menu. Links only say that they don't open, and Read Aloud is left out.
- Tab goes through every control, whatever Keyboard Navigation in System Settings says.
- The Motion page has no soft edge under its toolbar, and its rows clip their content while they grow, which the fade hides.
- Glass is above the Metal view, so the soft edge can't blur a glass panel that scrolls under a toolbar. The panel ends at the toolbar instead.
- The caret also blinks in a window that isn't in front.
- A surface that macOS doesn't hand over in time is asked for again in the next frame. That has not been seen in a run.
- In the Morph bench about 10 of 1,080 frames come late, a few because their own work takes longer than a refresh at 120 Hz.
- `pkg/ui/mac/smoke_mac.m` has tests of the native host that nothing in this workspace runs.

## Checking

`./b check`, `./b test PACKAGE`. To see a page as the screen shows it, native glass included, run `build/playground --page NAME` and then `scripts/shot.sh PID out.png`. Set `MISO_BACKGROUND=1` first and the window opens behind everything without taking the keyboard.
