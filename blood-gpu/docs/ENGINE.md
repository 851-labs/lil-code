# The engine and Blood upstream

`pkg/ui` and `pkg/abi` are changed copies of the packages of the same name in [Blood](https://github.com/anomalyco/blood). **They hold everything up to v0.0.23**, the version of the compiler in `workspace.blood`. Upgrade both together.

## Merge a newer release

1. Clone Blood somewhere outside this repository, with the tags of both releases.
2. `python3 scripts/merge-upstream.py CLONE v0.0.23 vNEW` reports which files merge, conflict, are new or are gone. Add `--write` to write them, with diff3 conflict markers, and to renew `scripts/upstream-files.txt`.
3. Resolve the conflicts. "What we do differently" below says which side wins. For a file that is `gone upstream`, `git log --diff-filter=D -- FILE` in the clone says where its contents went.
4. Look at each `new upstream` file: take it with its test, or add it to the list of what we left out.
5. Put the new version in `workspace.blood`, where `b` and the scripts read it, and the archive's checksum in `scripts/toolchain.sh`. Generated files come from their scripts: `./b headers` for the headers, then `pkg/ui/mac/build-metallib.sh` for the shaders. The tests name the others.
6. Run `./b check`, `./b test pkg/ui pkg/abi`, then the other packages. Compare the Pixelbook's pictures and `--bench` with those from before.
7. Change the version in this file.

A file that only we have shows as `only ours`. Upstream can't conflict with it, so put new things in files of our own where you can, and list them below. `./b style` compares the tables with the folders.

## Tests

`./b test pkg/ui pkg/abi` runs upstream's tests with ours. Some build small Mac programs with Apple's compiler; `b` starts them with `MISO_BACKGROUND=1`, so they open behind everything and never take the keyboard. `pkg/ui/mac/smoke_mac.m` draws into a texture and reads its pixels.

Where we differ on purpose, the test checks what we do and says why. When one fails after a merge, first ask whether upstream found a bug of ours.

What we left out of v0.0.23:

- `overscroll_*`: we have no stretch (see below).
- Everything for Linux, Windows, Android, iOS, the web and terminals, and the parts of shared tests that read those sources.
- The tests of `ui.kit`, `ui.app`, the examples, the live export, the inbox and the desktop package, which we don't hold. `kit_fixture_tests.blood` has the few controls of `ui.kit` that engine tests need.

## Files that only we have

Upstream has none of these, so a merge never touches them. Tests beside them, and the programs in `mac_tests` that they build, are left out here.

Blood, in `pkg/ui`:

| File | What it does |
| --- | --- |
| `anchor.blood` | keeps a panel beside a control while that moves, and tells it of a press elsewhere |
| `drop.blood` | files and pictures that are dropped on a node, pasted, or dragged out |
| `file_drop.blood` | files that a browser of files takes by their paths, and lends |
| `glass.blood` | glass and materials, declared as views |
| `look.blood` | how the Mac looks now: appearance, accent, accessibility options, system colors |
| `menu_host.blood` | the menu bar, context menus, alerts and file panels as data |
| `menu_kept.blood` | the menus, alerts and file panels of a window without a screen, for a tool to answer |
| `picture.blood` | pictures by name, which the renderer paints and keeps |
| `touch.blood` | which control is pressed, held and for how long, dragged or focused, for `draw` |
| `walk.blood` | a row of buttons that is one stop for Tab, with the arrow keys inside it |
| `field/area.blood` | the editor of many lines |
| `field/enter.blood` | what a field of one line selects when it gets the keyboard |
| `field/leave.blood` | keeps the unfinished text of an input method when its field is left |
| `field/line_spots.blood` | where the letters of a field of one line are, for input methods and assistive apps |
| `field/line_press.blood` | the mouse in fields of one line |
| `field/press.blood` | what a held press selects, for both kinds of editor |
| `field/text_input.blood` | tells input methods and the clipboard about an editor that the app draws itself |
| `inspect/access_lint.blood` | finds controls that a screen reader can't name |
| `inspect/outline.blood` | what a screen reader finds, as data for tools |
| `motion/roll.blood` | how scrolled content moves by itself, with AppKit's numbers |
| `routing/first_press.blood` | the press that brings a window forward, which presses nothing but scrollers and the edges of panes |
| `routing/scroll_input.blood` | wheels, trackpads and keys on scroll views |
| `routing/scrollers.blood` | scrollers: their size, fade, and drags on them |
| `routing/scroll_hold.blood` | keeps the reading position when a scroll view changes its size |
| `slab/fold.blood` | rows that open and close on one spring with the rows around them |
| `slab/lift.blood` | boxes that rise above their neighbours, with a shadow, on the way to a new place |
| `text/commands.blood` | the text commands that a person can put on a key: select a word, a line or a paragraph, change the case |
| `text/flow.blood` | wrapped text for editors: every line's start and every letter's place |
| `text/rich.blood` | paragraphs that mix fonts |
| `window/probe.blood` | times every frame, for the HUD, benches and replays |
| `window/runner.blood` | the loop over all windows of the app |

C, in `pkg/ui/mac`. An `.inc` is a part of `shell_mac.m`, `metal_mac.m`, `a11y_mac.m` or another file, which includes it:

| File | What it does |
| --- | --- |
| `a11y_parts_mac.h`, `a11y_actions_mac.inc`, `a11y_table_mac.inc`, `a11y_text_mac.inc` | what `a11y_mac.m` tells VoiceOver beyond upstream: actions and rotors, tables, and the text of fields |
| `access_probe_mac.m` | a program that prints what VoiceOver is told, for `mac_access_tests.blood` |
| `caret_mac.inc` | blinks the caret of a window at rest |
| `cover_mac.inc` | leaves out the frames of a window that nobody can see |
| `drag_mac.inc` | the clipboard and drags, for `drop.blood` |
| `file_drags_mac.inc` | drags of files by their paths, for `file_drop.blood` |
| `glass_mac.inc` | splits a frame where glass needs what is under it, and keeps the blurs |
| `keys_mac.inc` | what a key press means: a shortcut, text, or a command of the person's own key bindings |
| `look_mac.inc` | reads the system for `look.blood` |
| `menu_mac.inc` | AppKit's menus, alerts and panels, for `menu_host.blood` |
| `outlines_mac.inc`, `ui_outlines.h` | symbols that a package brings along as outlines, in one or more layers that can have colors of their own; `pkg/brand`, `pkg/tree_icons` and `pkg/file_icons` do |
| `pictures_mac.inc`, `ui_pictures.h` | paints and keeps the pictures of `picture.blood`; programs register painters |
| `picture_sources_mac.inc` | the pictures that a program makes in its own time, such as thumbnails |
| `place_mac.inc` | puts a window where the last one of its kind was |
| `probe_mac.h`, `probe_mac.m` | the frame records behind `window/probe.blood` |
| `probe_shell_mac.inc` | what a capture needs to know about a window |
| `quit_mac.inc` | answers another program that asks the app to quit, such as the Dock or a logout, with yes or no |
| `uploads_mac.inc` | draws new glyphs and icons into the atlases, which takes less memory than copying |

## What we do differently

What macOS does decides. We keep our side of a conflict in these places.

**Scrolling**
- Past an end, content follows the hand and comes back like in `NSScrollView` (`motion/roll.blood`, `routing/scroll_input.blood`). Upstream's `Overscroll.Stretch`, `Style.overscroll`, `Shown.scales_y` and `Ephemera.pixel_scale` are not here, so `Shown.scale_y_at` is `scale_at`.
- A step of a mouse wheel eases, unless motion is off. Steps that follow at once stay with the view that the first one moved. They pass to the one around it only after a pause.
- Scrollers are ours (`routing/scrollers.blood`).
- With a sheet open, keys scroll only what is in it. `Routing.prepare_at` therefore stages `top_modal` without shortcuts too.

**Drawing**
- What a squircle clips is cut along the inside of its border (`ClipCorners.bend`, `ClipRect.bend`). Upstream cuts a round arc, which leaves the ground bare in the corners, and has a lint rule against it (`SquircleClip`) that we took out.
- Targets hold encoded sRGB and blend it as it is, as Core Animation does. Upstream blends linear light and corrects its text for that; we don't need its correction.
- Text has CoreGraphics' weight for its color, so light text is heavier, and each weight has its own glyphs in the atlas. Ascent and descent are whole points.
- Text moves as a shift from where it rests. Icons are up to 256 pixels.
- System colors come from `Look`: labels, selection, and a 3 point focus ring directly around the control. `ui.Theme` has our colors.
- A frosted box in the base layer is a soft scroll edge (`PIPE_EDGE`). There are raised rows with a shadow, and dotted surfaces.
- Glass and materials are ours (`glass.blood`, `mac/glass_mac.inc`). Glass shows what the same frame drew under it, blurred and bent at the rim. Its optics are ported from ZeroKit (`THIRD_PARTY_NOTICES.md`): one texture of six blurred levels for each stop of the frame, redrawn whole when something that glass can see changes. Words and symbols on it can have vibrant ink (`Color.vibrant`), which adds light to the glass or takes it away in the pass that is open anyway. How frosted it is goes from the Mac's clear glass to its regular one (`GlassLook.frost`), and a theme chooses (`Metrics.frost`). A held thumb is a lens (`GlassLook.lens`), which draws what is under it in from its rim, and a press can send a ripple through glass (`GlassLook.ripple`). The numbers were checked against `NSGlassEffectView` on macOS 27.2.
- Two things about glass are our choice and not Apple's behaviour, so that words on it can be read. Small pieces, such as a toolbar's buttons, turn to the light or the dark look by what lies under them (`kit.glass_turn`, `Metrics.glass_turns` switches it off); Apple's keep the window's look. The GPU measures the brightness when it blurs (`fs_look`), nobody waits for it, and an event tells the app only when it has clearly changed. And large dark glass is dimmed further over bright things (`glass_dim`), so that labels keep a contrast of 4.5 and secondary text one of 3 over any color.
- Without a GPU of Apple's, clear glass shows a slightly blurred copy instead of what is under it. The window has one Metal layer, and none of macOS's glass or vibrancy, so a see-through sidebar is a solid tone. Upstream's `set_glass`, `set_overlay_hits` and overlay layer are gone. A view that the app hosts (`View.surface`) can't have content drawn over it.
- The caret of a window at rest blinks by drawing the last frame again with the caret lighter or darker (`mac/caret_mac.inc`, `QUAD_CARET`). Nothing is laid out for that. Upstream's `FieldBlink` and `FieldFocus` are gone.
- A window that nobody can see draws nothing, and its motion ticks slowly until it shows again, once a second if it never ends (`mac/cover_mac.inc`). So does one whose display is gone, and each window draws once when displays wake or change. `MISO_BACKGROUND=1` turns that off for captures.
- After five seconds, a window at rest keeps only the picture it shows: not its other drawables, nor its blurs. A blinking caret needs them, so a window with one keeps them.

**Input**
- `Look.full_screen` tells an app that the window's three buttons are gone.
- A press on the title bar moves the window only where nothing takes the mouse (`press_is_free`, then `WindowHost.move_window`). A control that is off takes it too. `View.moves_window` is for what covers content that scrolled under the bar.
- A press on an empty part of the window leaves the keyboard, and its ring, where they are. So does one on a control with `keep_focus`, also when its `on_input` takes the press.
- The click that brings a window forward presses nothing, except a scroller or the edge of a pane (`routing/first_press.blood`). With Command held it leaves the window behind, on glass too.
- Keys go through the person's own key bindings, and an input method is offered every key without Command while an editor has the caret, and hears the modifier keys (`mac/keys_mac.inc`). The menu bar is offered shortcuts without Command too, and Cmd+` stays with macOS. The shell tells an input method when the caret moved, and where each letter is, marked ones too (`View.text_spot`), so its candidates stay beside them.
- Declaring a field of one line measures it with the host, through the cache that `View.text_flow` uses. Upstream leaves that to the app, with `TextField.layout`, and otherwise gives every letter the same width.
- `View.key_first` hears a key before what has the keyboard, and `View.any_key` every key, for sequences such as Ctrl-B then %. While there is an `any_key`, keys skip the menu bar and input methods (`IME_HOLDS_KEYS`).
- An editor whose letters are commands says so with `View.text_commands` (`IME_COMMANDS`). Keys then skip input methods but not the menu bar, Option types the letter of the layout, and an accent doesn’t wait for a letter.
- `View.text_input` is our editor (`field/area.blood`). With the focus in one, the clipboard is read at once. An app can read it too, when a person asks for that (`Cmds.read_clipboard`).
- The menu bar comes from the app (`mac/menu_mac.inc`). Context menus carry symbols, headers, destructive items and standard commands (wire version 2). Undo and Redo are on only when they would do something, and Hide and Quit name the app. While the window has a sheet, one of macOS or one it draws (`has_sheet`), its items are off, except those marked `Menu.app_wide`, and so are Close and Full Screen.
- Files and pictures come from the clipboard and from drags (`drop.blood`, `mac/drag_mac.inc`). Every text field takes dropped text and links, and selected text can be dragged to move or copy it.
- Dividers show macOS 15's cursors for columns and rows.
- The button under a mouse's wheel arrives as `Middle`. Further buttons do nothing.
- One committed text can be long, for dictation (`ui_ime.h`). Clicks count up within half a second.
- A gesture that ends over a view that takes the wheel still lets go of stretched content.
- The owner doesn't want spelling, autocorrect, Writing Tools, Look Up or Services. Don't take upstream's work on them.

**Accessibility**
- A box without a name isn't in the tree; what is in it counts as its parent's. There are more roles, text ranges, help, heading levels and "open the shortcut menu". `inspect/access_lint.blood` finds controls without a name.
- A list with numbered rows is a table with rows, cells and one column, as `NSTableView` has it.
- Each control offers only the actions and states it has. The words of a control aren't said again by the text inside it. Search and secret fields have roles of their own, and only what opens says whether it is open.
- VoiceOver's increment and decrement move a slider, and widen the pane on either side of a divider.

**Host functions**
- We have more of them, and `ui_host_abi_gen.h` declares them all. After a change to one, or to a struct that C or Metal shares, `./b headers` writes that file, `mac/ui_types.h` and `mac/ui_types.metal.inc` from the Blood. Tests in `window_host_tests.blood` and `gpu_abi_tests.blood` fail when one is old.

**Windows**
- AppKit remembers where windows were (`mac/place_mac.inc`).
- When another program or a logout asks the app to quit, it closes its windows and then says yes (`mac/quit_mac.inc`). With `Shell.on_quit` the app is asked first and can say no, which stops a logout.
- `ui.app.Runner` (`window/runner.blood`) runs all windows of an app as equals. It is smaller than upstream's.

**Limits**
- A frame can measure more text (`MAX_MEASURE_ENTRIES`, `MAX_MEASURE_BYTES` and `MAX_MEASURE_PENDING`). `ui.Style` is larger, and tests that hold its size have ours.

## Our changes inside upstream's Mac files

These are the edits in `shell_mac.m`, `metal_mac.m` and `a11y_mac.m` themselves, which a merge can conflict with. "Dev" is upstream's `dev` branch, read on 26 December 2026.

| What | Why | Dev |
| --- | --- | --- |
| Quitting asks the app, and answers yes or no | a logout must stop when a person cancels | has another way: it always answers that the app quits, so keep ours |
| The middle button is an event of its own | closing tabs | has it, with the right button and drags too: take theirs and drop ours |
| Committed text of up to 4 MB | dictation | has it, without a limit and for marked text too: take theirs and drop ours |
| Encoded sRGB targets, CoreGraphics' weight of text, whole ascents | text and colors as in other Mac apps | no |
| Glass, edges and pictures in the middle of a frame | see "Drawing" above | no |
| Frames that nobody sees are left out, and drawables given back | battery and memory | no |
| The person's key bindings, secure input, places of letters | typing as in other Mac apps | no |
| Input methods and assistive apps can replace a part of the text, all of it or nothing | dictation corrects words, and a full queue must not make it hit others | no: it ignores the part they name |
| The app's own menu bar, menus, panels and alerts | upstream has a fixed menu bar | no |
| Drags of files, pictures and text | see "Input" above | no |
| Windows remember their place, and move by free parts of the title bar | as in other Mac apps | no |
| More roles, actions, tables, rotors and text for VoiceOver | see "Accessibility" above | no |

Dev also has fixes that we don't have and want with the next release: a glyph that found no room is tried again (`45de7cd1`), emoji are a little smaller (`cf9017fc`), and hotkeys have no fixed number (`7c0f8633`). It counts sizes of text in 64ths of a point and not in 16ths (`50211dde`), which our `size_milli` has to follow.
