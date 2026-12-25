# Tools for looking and measuring

```sh
./b pixelbook [story] [flags] # build and open Pixelbook
./b pixelbook --review [story ...]  # capture stories as the Swift Pixelbook does
./b playground [flags]        # build and open the playground
./b playground --bench PAGE   # replay an interaction and print a report as JSON
./b review [page ...]        # capture pages in every look, into build/review/sheet.png
./b hot [playground] [flags] # open Pixelbook or the playground and load every saved change into it
python3 scripts/measure.py   # time clean and incremental builds, about a minute
```

## Flags

Pixelbook takes `--page`, `--light`, `--dark`, `--hud`, `--script`, `--shot`, `--out`, `--bench` and `--list`. A story can follow without `--page`. Its bench scripts are in `apps/pixelbook/bench/`, by the name of the story. The rest of the table is for the playground.

| Flag | What it does |
| --- | --- |
| `--page NAME`, `--light`, `--dark` | where to start |
| `--hud` | show the frame HUD; ⌃⌘P toggles it |
| `--script FILE` | replay events, then quit |
| `--shot NAME` | capture the page at rest, then quit |
| `--out FOLDER` | where captures go; `build/shots` without it |
| `--list` | print the pages |
| `--tour`, `--probe` | Materials: run every change in a loop; mark the edges for `scripts/pane-motion.swift` |
| `--pick N` | Menus: close an open menu after 2.5 s, choosing item N, or none for 0 |
| `--scroll POSE` | Scrolling: hold a state for a picture, such as `over` or `pull` |
| `--demo [NAME]` | Composer and Transcript: run the page's own script. Morph: `send`, `follow`, `back` or `everything` |
| `--slow`, `--calm` | Morph: slow motion, and Reduce Motion for this window |
| `-AppleShowScrollBars Always` | scrollers that always show, as with a mouse |

`--light` and `--dark` hold that look. Without them the gallery follows the Mac.

`--bench`, `--script` and `--shot` open the window behind the others and leave the keyboard and the front app alone (`MISO_BACKGROUND=1`). The window still looks active. Captures need the Screen Recording permission for the terminal.

## HUD

Each bar is the time since the last frame, up to 120 of them. The lines are one and two refreshes. Orange missed one refresh, red missed more. Green is the CPU time of the frame itself.

The table is the time from frame to frame, our CPU work and the GPU's. A frame is late when it comes more than a refresh after the last one while something moves or while events stream in, as in a scroll or a drag. After a pause, it's late when it answers its event later than a refresh. A pause of the hand isn't a gap.

When the HUD is off, the hooks in the engine are one branch each.

## Replays

One line is a time in seconds and an action. The start of `pkg/replay/script.blood` lists them. `press Send` clicks what VoiceOver calls "Send", so a replay survives a new layout. `side press Accounts` does it in the window beside the main one, and `side shot NAME` captures that window. `shot NAME` stops the app's clock while it captures, which gives sharp pictures from the middle of an animation. It captures twice and keeps the second picture, because macOS brings a covered window up to date only when somebody looks at it. `scripts/shot.sh` does the same.

`--bench PAGE` plays `apps/playground/bench/PAGE.txt`, or a general tour of the page when there is no such file. Write one for a page that moves. The script stops after 14 s, also when it still waits for a page to settle. The report then says `cut_short`. With the rest around it, a bench window is gone after about 20 s.

## Report

Everything is in milliseconds. `frames.with_a_gap` says how many frames had one to follow. If it's 0, nothing moved and nothing was measured. `frames_with_too_much_work` counts frames whose CPU work alone took longer than a refresh. If gaps come without those, look at the GPU time or at what else the Mac is doing. `idle.frames` must be 0, or about 9 in 1.5 s where a caret blinks. Composer draws on, because its samples include a spinner. Gaps count as over 8.3 or 16.7 ms when they are over by more than 1 ms. `gaps_timed_by` says how gaps were timed. `display` is when a frame was shown. macOS doesn't tell for a window that others cover, so `submission` is when the frame was handed over. That includes the app's own delays but not the window server's. A busy Mac causes gaps of its own: repeat a run before believing one.

## Review

A page that crashes or never opens doesn't stop the others. The sheet and the last lines name what is missing, and the command fails.

## Hot reload

A change takes about 2.5 s to show on a busy M-series Mac. The window, the page and its state stay. When `State` changes shape, only the page and theme stay. Changes to C code, to the fields of `Kept` in either `hot.blood` or to packages' settings need a restart. A change that doesn't compile prints the error and leaves the window as it was.

## Build times

Medians on a 14-core Mac with a load of 12 from other work, from `scripts/measure.py`: clean 5.1 s, nothing changed 0.07 s, after an edit 0.9 s to check, 1.6 s to build, 2.4 s for a hot image.
