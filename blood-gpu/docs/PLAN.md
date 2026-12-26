# Plan and rules

## Layers

Everything is drawn in one Metal layer, glass and materials too. What a view declares later lies over what came before, and everything with `overlay: true` lies over the rest.

- `v.pane(…, .Sidebar, …)` and the other materials are solid tones from the tokens, because Metal can't see the desktop behind the window.
- `v.glass_panel(…)` and `v.glass` show what the same frame drew under them, blurred, with a bent rim. The frame stops once for each level of glass and goes on with it (`pkg/ui/mac/glass_mac.inc`). A blur is kept until something under it changes, so glass over content that rests costs almost nothing.

## Rules

- Match the Swift app at rest: same metrics, colors, type and wording. Be bolder in motion.
- A sent message flies from the composer to its bubble (`pkg/kit/transcript/flight.blood`). The Swift app doesn't do this. It is ours on purpose, so don't remove it to match.
- Every animation is a spring that can be interrupted and keeps its velocity. Reduce Motion replaces movement with a fade.
- Colors, sizes and springs come from `pkg/kit`. A view never invents a number that a token has.
- An idle window draws nothing. A blinking caret only sends the last frame again, and nothing is laid out for it.
- One selection at a time, in lists as in text. A switch to another thread changes everything at once, without a fade between two threads.
- What scrolls under a toolbar gets the soft edge of `kit.scroll`, and what is on the toolbar is on the overlay.
- What belongs to the trailing edge is measured from there, so it doesn't lag when a pane moves.
- Every control works by keyboard (Tab follows Keyboard Navigation in System Settings, as in AppKit), has a name for VoiceOver, and shows focus only for the keyboard.
- Native means menus, dialogs, cursors, input methods and the frame of the window. Never embed an AppKit control.

## Known limits

- It has only been run on macOS 27, on Apple silicon.
- The caret also blinks in a window that isn't in front.

## Checking

`./b pictures [NAME ...]` compares what the galleries draw with the approved pictures in `pictures/` and shows each difference in `build/pictures`. After looking at them, `./b pictures [NAME ...] --approve` keeps the new ones.

`./b check`, `./b test PACKAGE`. To see a page as the screen shows it, run `build/miso_ui SECTION` and then `scripts/shot.sh PID out.png`. Set `MISO_BACKGROUND=1` first and the window opens behind everything without taking the keyboard.
