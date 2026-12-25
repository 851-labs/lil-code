# Tools for looking and measuring

```sh
./b pixelbook [flags]        # build and open the gallery
./b pixelbook --bench PAGE   # replay an interaction and print a report as JSON
./b review [page ...]        # capture pages in every look, into build/review/sheet.png
./b hot [flags]              # open the gallery and load every saved change into it
python3 scripts/measure.py   # time clean and incremental builds, about a minute
```

## Flags of the gallery

| Flag | What it does |
| --- | --- |
| `--page NAME`, `--light`, `--dark` | where to start |
| `--hud` | show the frame HUD; ⌃⌘P toggles it |
| `--script FILE` | replay events, then quit |
| `--shot NAME` | capture the page at rest, then quit |
| `--out FOLDER` | where captures go; `build/shots` without it |
| `--list` | print the pages |

`--bench`, `--script` and `--shot` open the window behind the others and leave the keyboard and the front app alone (`LIL_BACKGROUND=1`). The window still looks active. Captures need the Screen Recording permission for the terminal.

## HUD

Each bar is the time since the last frame, up to 120 of them. The lines are one and two refreshes. Orange missed one refresh, red missed more. Green is the CPU time of the frame itself. Gaps count only while something moves. When it's off, the hooks in the engine are one branch each.

## Replays

One line is a time in seconds and an action. The start of `apps/pixelbook/script.blood` lists them. `press Send` clicks what VoiceOver calls "Send", so a replay survives a new layout. `shot NAME` stops the app's clock while it captures, which gives sharp pictures from the middle of an animation.

`--bench PAGE` plays `apps/pixelbook/bench/PAGE.txt`, or a general tour of the page when there is no such file. Write one for a page that moves. It stops after 20 s at most.

## Report

Everything is in milliseconds. `idle.frames` must be 0. Gaps count as over 8.3 or 16.7 ms when they are over by more than 1 ms. `gaps_timed_by` says how gaps were timed. `display` is when a frame was shown. macOS doesn't tell for a window that others cover, so `submission` is when the frame was handed over. That includes the app's own delays but not the window server's. A busy Mac causes gaps of its own: repeat a run before believing one.

## Hot reload

A change takes about 2.5 s to show on a busy M-series Mac. The window, the page and its state stay. When `State` changes shape, only the page and theme stay. Changes to C code, to the fields of `Kept` in `apps/pixelbook/hot.blood` or to packages' settings need a restart. A change that doesn't compile prints the error and leaves the window as it was.

## Build times

Medians on a 14-core Mac with a load of 12 from other work, from `scripts/measure.py`: clean 5.1 s, nothing changed 0.07 s, after an edit 0.9 s to check, 1.6 s to build, 2.4 s for a hot image.
