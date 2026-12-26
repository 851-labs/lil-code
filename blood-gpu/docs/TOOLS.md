# Tools for looking and measuring

```sh
./b pixelbook [story] [flags] # build and open Pixelbook
./b pixelbook --review [story ...]  # capture stories as the Swift Pixelbook does
./b miso-ui [section] [flags] # build and open Miso UI
./b miso-ui changes --bench   # replay an interaction and print a report as JSON
./b pictures [name ...]       # compare sections and stories with the approved pictures
./b review [section ...]      # capture sections of Miso UI in every look, into build/review/sheet.png
./b hot [miso-ui] [flags]     # open Pixelbook or Miso UI and load every saved change into it
python3 scripts/measure.py   # time clean and incremental builds, about a minute
./b headers                  # write the headers that the engine's C and Metal share with its Blood
./b style                    # line lengths, parameter counts, lint warnings and the order of packages
```

`scripts/test-live.sh ../server/target/debug/miso` runs the tests of `pkg/live` that need a server, on disposable profiles. `./b test` alone passes them without running them. Build the server first, in `../server`.

`./b style` fails when a package has more long lines, functions with over 8 parameters or lint warnings than `scripts/style-allowance.json` lets it have. After a cleanup, `./b style --shrink` lowers the allowance. Never raise it by hand. It also fails when a package or a folder uses one that [STRUCTURE.md](STRUCTURE.md) puts above it, or when a package names one it doesn't use, and when the tables of our own files in [ENGINE.md](ENGINE.md) are out of date. Of `pkg/ui` and `pkg/abi` it checks only that; they and generated bindings are left out of the rest, and so are lines that only a string makes long.

## Flags

A story or a section can follow without `--page`.

| Flag | What it does |
| --- | --- |
| `--page NAME`, `--light`, `--dark` | where to start |
| `--theme NAME` | the theme to start with: `mac`, `grid` or `clay` |
| `--hud` | show the frame HUD; ⌃⌘P toggles it |
| `--script FILE` | replay events, then quit |
| `--shot NAME` | capture the page at rest, then quit |
| `--out FOLDER` | where captures go; `build/shots` without it |
| `--list` | print the stories or sections |
| `--slow`, `--calm` | slow motion, and Reduce Motion for this window |
| `--bench` | replay a script, print a report, then quit |
| `--pictures [name ...]`, `--approve` | compare with the approved pictures, or replace them; `./b pictures` runs both galleries |
| `--review [story ...]` | Pixelbook: capture stories, in `build/pixelbook-review/` without `--out` |
| `--wide N` | Miso UI: how wide the window opens, 820 at least and 1240 without it |
| `--benchmarks FOLDER` | Pixelbook: where the Benchmarks page keeps its reports |
| `--transcript MODE` | Pixelbook: measure the frames of a transcript without the page. `MODE` is `quick`, `baseline`, `memory`, `verify` or `limits`. `--case`, `--repeat`, `--output`, `--revision` and `--against` can follow |
| `--probe` | Miso UI: glass between marks, for `scripts/pane-motion.swift` |
| `-AppleShowScrollBars Always` | scrollers that always show, as with a mouse |

`--light` and `--dark` hold that look. Without them the gallery follows the Mac.

`--bench`, `--script` and `--shot` open the window behind the others and leave the keyboard and the front app alone (`MISO_BACKGROUND=1`). The window still looks active, Keyboard Navigation is on, and a double click has 0.5 s. Captures need the Screen Recording permission for the terminal. A window that nobody can see draws no frames, except with `MISO_BACKGROUND=1`. `MISO_BACKGROUND=rest` opens one behind the others that rests as usual.

## Pictures

`./b pictures` draws every section of Miso UI and the main stories of Pixelbook, light and dark, and compares them with `pictures/`. It needs no window and no permission, and takes seconds. The clock moves by the same step in every frame, so the same code gives the same pixels. For what changed it writes the approved picture, the new one and the changed pixels in red side by side to `build/pictures/NAME.diff.png`, and fails. What has no approved picture yet is only listed, with its picture in `build/pictures`. Look at them, then run it with `--approve`. Names limit both to those sections and stories. A story outside the main ones, like `markdown`, is drawn when it is named.

They have the accent color of the Mac that draws them. What macOS draws isn't in them: native glass, materials, menus and the title bar. For those, use `./b review`.

## HUD

Each bar is the time since the last frame, up to 120 of them. The lines are one and two refreshes. Orange missed one refresh, red missed more. Green is the CPU time of the frame itself.

The table is the time from frame to frame, our CPU work and the GPU's. A frame is late when it comes more than a refresh after the last one while something moves or while events stream in, as in a scroll or a drag. After a pause, it's late when it answers its event later than a refresh. A pause of the hand isn't a gap.

When the HUD is off, the hooks in the engine are one branch each.

## Replays

One line is a time in seconds and an action. The start of `pkg/replay/script.blood` lists them. `press Send` clicks what VoiceOver calls "Send", so a replay survives a new layout. `side press Accounts` does it in the window beside the main one, and `side shot NAME` captures that window. `shot NAME` stops the app's clock while it captures, which gives sharp pictures from the middle of an animation. It captures twice and keeps the second picture, because macOS brings a covered window up to date only when somebody looks at it. `scripts/shot.sh` does the same.

`--bench` plays the script of its story or section in the `bench` folder of the app. Pixelbook has a general tour for stories without one, and Miso UI scrolls through its whole page when no section is named. The script stops after 14 s, also when it still waits for a page to settle. The report then says `cut_short`. With the rest around it, a bench window is gone after about 20 s.

## Report

Everything is in milliseconds. `frames.with_a_gap` says how many frames had one to follow. If it's 0, nothing moved and nothing was measured. `frames_with_too_much_work` counts frames whose CPU work alone took longer than a refresh. If gaps come without those, look at the GPU time or at what else the Mac is doing. `idle.frames` must be 0, also where a caret blinks: Core Animation fades it. Gaps count as over 8.3 or 16.7 ms when they are over by more than 1 ms. `gaps_timed_by` says how gaps were timed. `display` is when a frame was shown. macOS doesn't tell for a window that others cover, so `submission` is when the frame was handed over. That includes the app's own delays but not the window server's. A busy Mac causes gaps of its own: repeat a run before believing one.

## Review

A section that crashes or never opens doesn't stop the others. The sheet and the last lines name what is missing, and the command fails.

## Hot reload

A change takes about 2.5 s to show on a busy M-series Mac. The window, the page and its state stay. When `State` changes shape, only the page and theme stay. Changes to C code, to the fields of `Kept` in `pkg/replay/hot.blood` or to packages' settings need a restart. A change that doesn't compile prints the error and leaves the window as it was.

## Build times

`scripts/measure.py` times clean builds and builds after an edit. A busy Mac doubles them, so compare runs with a similar load.
