# The engine and Blood upstream

`pkg/ui` and `pkg/abi` are changed copies of the packages of the same name in [Blood](https://github.com/anomalyco/blood). **They hold everything up to v0.0.23**, the version of the compiler in `scripts/toolchain.sh`. Upgrade both together.

## Merge a newer release

1. Clone Blood somewhere outside this repository, with the tags of both releases.
2. `python3 scripts/merge-upstream.py CLONE v0.0.23 vNEW` reports which files merge, conflict, are new or are gone. Add `--write` to write them, with diff3 conflict markers.
3. Resolve the conflicts. "What we do differently" below says which side wins.
4. Look at each `new upstream` file: take it with its test, or add it to the list of what we left out.
5. Put the new version and checksum in `scripts/toolchain.sh`, `b` and `workspace.blood`. Generated files come from their scripts: `pkg/ui/mac/build-metallib.sh` for the shaders, and the tests name the others.
6. Run `./b check`, `./b test pkg/ui pkg/abi`, then the other packages. Compare the Pixelbook's pictures and `--bench` with those from before.
7. Change the version in this file.

A file that only we have shows as `only ours`. Upstream can't conflict with it, so put new things in files of our own where you can.

## Tests

`./b test pkg/ui pkg/abi` runs upstream's tests with ours. Some build small Mac programs with Apple's compiler; `b` starts them with `MISO_BACKGROUND=1`, so they open behind everything and never take the keyboard. `pkg/ui/mac/smoke_mac.m` draws into a texture and reads its pixels.

Where we differ on purpose, the test checks what we do and says why. When one fails after a merge, first ask whether upstream found a bug of ours.

What we left out of v0.0.23:

- `overscroll_*`: we have no stretch (see below).
- Everything for Linux, Windows, Android, iOS, the web and terminals, and the parts of shared tests that read those sources.
- The tests of `ui.kit`, `ui.app`, the examples, the live export, the inbox and the desktop package, which we don't hold. `kit_fixture_tests.blood` has the few controls of `ui.kit` that engine tests need.

## What we do differently

What macOS does decides. We keep our side of a conflict in these places.

**Scrolling**
- Past an end, content follows the hand and comes back like in `NSScrollView` (`motion/roll.blood`, `routing/scroll_input.blood`). Upstream's `Overscroll.Stretch`, `Style.overscroll`, `Shown.scales_y` and `Ephemera.pixel_scale` are not here, so `Shown.scale_y_at` is `scale_at`.
- A step of a mouse wheel eases, unless motion is off. Steps that follow at once stay with the view that the first one moved. They pass to the one around it only after a pause.
- Scrollers are ours (`routing/scrollers.blood`).

**Drawing**
- Targets hold encoded sRGB and blend it as it is, as Core Animation does. Upstream blends linear light and corrects its text for that; we don't need its correction.
- Text has CoreGraphics' weight for its color, so light text is heavier, and each weight has its own glyphs in the atlas. Ascent and descent are whole points.
- Text moves as a shift from where it rests. Icons are up to 256 pixels.
- System colors come from `Look`: labels, selection, and a 3 point focus ring directly around the control. `ui.Theme` has our colors.
- A frosted box in the base layer is a soft scroll edge (`PIPE_EDGE`). There are raised rows with a shadow, and dotted surfaces.
- Surfaces have an opacity and a tint, and fade out as ghosts.
- A window with native panes shows its pixels as layer contents (`mac/layer_ring_mac.inc`). There Core Animation blinks the caret from a layer of its own (`mac/caret_mac.inc`, `QUAD_CARET`), so a window at rest draws nothing. Upstream's `FieldBlink` and `FieldFocus` are gone.
- A window that nobody can see draws nothing, and its motion ticks slowly until it shows again (`mac/cover_mac.inc`). `MISO_BACKGROUND=1` turns that off for captures.
- A window at rest gives its spare surfaces back after a second, and the last ones four seconds later.

**Input**
- A press on an empty part of the window leaves the keyboard, and its ring, where they are.
- `View.text_input` is our editor (`field/area.blood`). With the focus in one, the clipboard is read at once.
- The menu bar comes from the app (`mac/menu_mac.inc`). Context menus carry symbols, headers, destructive items and standard commands (wire version 2).
- Files and pictures come from the clipboard and from drags (`drop.blood`, `mac/drag_mac.inc`).
- One committed text can be long, for dictation (`ui_ime.h`). Clicks count up within half a second.
- A gesture that ends over a view that takes the wheel still lets go of stretched content.
- The owner doesn't want spelling, autocorrect, Writing Tools, Look Up or Services. Don't take upstream's work on them.

**Accessibility**
- A box without a name isn't in the tree; what is in it counts as its parent's. There are more roles, text ranges, help, heading levels and "open the shortcut menu". `inspect/access_lint.blood` finds controls without a name.

**Host functions**
- We have more of them, and `ui_host_abi_gen.h` declares them all. It is the text of `ui.host_abi_c_header()`; a test in `window_host_tests.blood` fails when it is old.

**Windows**
- AppKit remembers where windows were (`mac/place_mac.inc`). `ui.app.Runner` (`window/runner.blood`) runs all windows of an app as equals. It is smaller than upstream's.

**Limits**
- A frame can measure more text (`MAX_MEASURE_ENTRIES`, `MAX_MEASURE_BYTES` and `MAX_MEASURE_PENDING`). `ui.Style` is larger, and tests that hold its size have ours.
