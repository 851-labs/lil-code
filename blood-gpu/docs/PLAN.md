# Plan and rules

## Layers, back to front

1. Sidebar and inspector materials: `v.pane(…, .Sidebar, …)`. macOS draws them. Content over them has no background.
2. The Metal view with nearly everything.
3. Liquid Glass: `v.glass_panel(…)`. macOS draws the glass from the live pixels under it.
4. The overlay Metal layer: everything with `overlay: true`, which includes what sits on glass.

`Window.present` places native panes in the same transaction as the frame (`pkg/ui/native.blood`, `pkg/ui/mac/native_mac.inc`). Panes never take input; Metal does. A window with panes shows its pixels as plain layer contents (`pkg/ui/mac/layer_ring_mac.inc`), because a Metal drawable appears one frame after the glass. Everything with `overlay: true` is above all glass, so one panel can't cover the words on another. `scripts/pane-motion.swift` measures glass against Metal in `build/miso_ui --probe`.

## Rules

- Match the Swift app at rest: same metrics, colors, type and wording. Be bolder in motion.
- A sent message flies from the composer to its bubble (`pkg/kit/transcript/flight.blood`). The Swift app doesn't do this. It is ours on purpose, so don't remove it to match.
- Every animation is a spring that can be interrupted and keeps its velocity. Reduce Motion replaces movement with a fade.
- Colors, sizes and springs come from `pkg/kit`. A view never invents a number that a token has.
- An idle window draws nothing. Core Animation blinks the caret, so that takes no frames either.
- One selection at a time, in lists as in text. A switch to another thread changes everything at once, without a fade between two threads.
- What scrolls under a toolbar gets the soft edge of `kit.scroll`, and what is on the toolbar is on the overlay.
- What belongs to the trailing edge is measured from there, so it doesn't lag when a pane moves.
- Every control works by keyboard (Tab follows Keyboard Navigation in System Settings, as in AppKit), has a name for VoiceOver, and shows focus only for the keyboard.
- Native means menus, dialogs, materials and glass. Never embed an AppKit control.

## Known limits

- It has only been run on macOS 27, on Apple silicon. The look without glass is the fallback, forced on the same Mac.
- Glass is above the Metal view, so the soft edge can't blur a glass panel that scrolls under a toolbar. The panel ends at the toolbar instead.
- The caret also blinks in a window that isn't in front.
- A surface that macOS doesn't hand over in time is asked for again in the next frame. That has not been seen in a run.

## Checking

`./b pictures [NAME ...]` compares what the galleries draw with the approved pictures in `pictures/` and shows each difference in `build/pictures`. After looking at them, `./b pictures [NAME ...] --approve` keeps the new ones.

`./b check`, `./b test PACKAGE`. To see a page as the screen shows it, native glass included, run `build/miso_ui SECTION` and then `scripts/shot.sh PID out.png`. Set `MISO_BACKGROUND=1` first and the window opens behind everything without taking the keyboard.
