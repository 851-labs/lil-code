# Tools for looking and measuring

```sh
./b pixelbook [story] [flags] # build and open Pixelbook
./b pixelbook --review [story ...]  # capture stories and each of their variants
./b miso-ui [section] [flags] # build and open Miso UI
./b miso-ui changes --bench   # replay an interaction and print a report as JSON
./b pictures [name ...]       # compare sections and stories with the approved pictures
./b review [section ...]      # capture sections of Miso UI in every look, into build/review/sheet.png
./b file-explorer [FOLDER]    # the File Explorer. In a window its files are made up, under /Home/sam
./b git                      # Miso Git. For now its repository is made up
./b drive start code FOLDER   # run an app without a window and drive it from the command line, see below
./b hot [miso-ui] [flags]     # open Pixelbook or Miso UI and load every saved change into it
python3 scripts/measure.py   # time clean and incremental builds, about a minute
./b headers                  # write the headers that the engine's C and Metal share with its Blood
./b sanitize [asan|ubsan|tsan] [folder ...]  # memory errors, undefined behavior and data races in our C
./b style                    # line lengths, parameter counts, lint warnings and the order of packages
```

`scripts/test-live.sh ../server/target/debug/miso` runs the tests that need a server, on disposable profiles. They have the tag `real-server`, and `./b test` leaves them out. Build the server first, in `../server`.

`./b test pkg/disk` tests a package, a folder or a file by its path. A bare word such as `disk` would mean any function with that name, so `./b test` refuses one that is a package’s folder.

`./b sanitize` runs the tests of each folder with C in it under each sanitizer, one after the other. The small Mac programs that the engine's tests build are checked as well. Run it with the folder after a change to its C, and as a whole before a release. A failure leaves its whole output in `build`. Tests on virtual time can’t run this way, and it says how many.

`./b style` fails when a package has more long lines, functions with over 8 parameters or lint warnings than `scripts/style-allowance.json` lets it have. After a cleanup, `./b style --shrink` lowers the allowance. Never raise it by hand. Before that, `scripts/style_tests.py` checks the checker, on a small workspace with one offence for each rule. A new rule gets its example there. It also fails when a package’s name isn’t its path, when one is in the folder of an app and something else uses it, when a package in `pkg` is for a single app, when a package or a folder uses one that [STRUCTURE.md](STRUCTURE.md) puts above it, or when a package names one it doesn't use, and when the tables of our own files in [ENGINE.md](ENGINE.md) are out of date. Of `pkg/ui` and `pkg/abi` it checks only that; they and generated bindings are left out of the rest, and so are lines that only a string makes long.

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
| `--headless` | no window: see [Without a window](#without-a-window). It goes with `--script`, `--shot` and `--bench` |
| `--size WxH`, `--scale 1` or `2` | the window of `--headless`, in points, and how many pixels a point has |
| `--listen NAME` | take requests from `./b drive` under this name, only with `--headless` |
| `--pictures [name ...]`, `--approve` | compare with the approved pictures, or replace them; `./b pictures` runs both galleries |
| `--review [story ...]` | Pixelbook: capture stories, in `build/pixelbook-review/` without `--out` |
| `--wide N` | Miso UI: how wide the window opens, 820 at least and 1240 without it |
| `--benchmarks FOLDER` | Pixelbook: where the Benchmarks page keeps its reports |
| `--transcript MODE` | Pixelbook: measure the frames of a transcript without the page. `MODE` is `quick`, `baseline`, `memory`, `verify` or `limits`. `--case`, `--repeat`, `--output`, `--revision` and `--against` can follow |
| `-AppleShowScrollBars Always` | scrollers that always show, as with a mouse |

`--light` and `--dark` hold that look. Without them the gallery follows the Mac.

`--bench`, `--script` and `--shot` open the window behind the others and leave the keyboard and the front app alone (`MISO_BACKGROUND=1`). The window still looks active, Keyboard Navigation is on, and a double click has 0.5 s. Captures need the Screen Recording permission for the terminal. A window that nobody can see draws no frames, except with `MISO_BACKGROUND=1`. `MISO_BACKGROUND=rest` opens one behind the others that rests as usual.

## Without a window

For agents, and for everybody who wants to try an app without giving up the screen. The app has its normal state and its real files, but no window, no Dock icon and no menu bar. It needs no permission. Give Miso Code a folder that you made for this: it saves for real.

```sh
./b drive start code /Projects/lamp --light   # builds, starts, waits until it rests, prints the name: code-1
./b drive tree                                # what a screen reader finds
./b drive do 'press README.md' 'key cmd+down' 'type Hello ' 'key cmd+s'
./b drive shot lamp.png
./b drive stop
```

`start` takes `code`, `file-explorer`, `git`, `pixelbook` or `miso-ui`, the app's own flags and `--name NAME`. The other commands mean the only app of this checkout, or the one after `--name`. `list` shows all, and `logs` prints what an app wrote to the terminal, also after its end. `stop --all` ends those that `start` started from this checkout. An app that nobody asks for anything ends after 30 minutes. Miso Code keeps its recent projects in a folder of its own that goes with `stop`, unless `--data` names one. The File Explorer has made-up files here too, unless you give it real ones with `--home FOLDER --data FOLDER`, which only works without a window: `./b drive box FOLDER` makes both, and the app refuses every folder that isn’t from there, is outside the temporary folders, or has to do with a real home. Miso Git shows a real repository with `--repo FOLDER`, which has to be in such a home: git uses the `.gitconfig` there.

The tree has a line for each control. Groups that say nothing are left out, and long texts are cut without `--full`.

```
window main 1240x820
#7 group "Explorer" 992,0 248x820
  #10 list "Files" 992,78 248x742
    #11 list item "src" = "level 1" (collapsed) 992,82 248x24
#17 splitter "Resize sidebar" = "248" 988,0 8x820
```

That is the number, the role, the name, `=` the value, `hint` and the help, the states, the place from the top left and the size in points. `press #11` or `press src` clicks its middle. A number stays with its control while that is there and isn't given to another one, so ask for the tree again after the view changed. What is typed into a password field is only `hidden`. `tree --json` has the same with whole texts.

`do` takes the actions of [replays](#replays) without a time. It answers once everything rests, and stops at the first line that fails: no control has that name (it gives the nearest ones), it is disabled or scrolled away, nothing has the keyboard, or a dialog is in the way. If something never stops moving, it says so after 3 s. `wait` waits for up to 10 s, also for files that are still being read.

Menus, alerts and file dialogs of macOS don't open. The tree shows what they would, at the top. `do 'pick 2'` takes an item or button by its number, `pick 0` closes it, and `do 'choose /Projects/lamp'` answers a file dialog. `side press Accounts` works in the window that the tree calls `beside`.

What it can't show or do: the title bar, the menu bar and its shortcuts that macOS handles itself, input methods, dragging files in, and VoiceOver. The clipboard is the app's own and starts empty. Pictures don't have what macOS draws. Links and Reveal in Finder do nothing, and Pixelbook's Benchmarks page needs a window. What Miso Code deletes goes to `trash` in its `--data` folder and not to the person's Trash. Undo brings it back while the app runs. After that the folder is gone, unless `--data` named it.

The app listens on a socket in `miso-drive` in the person's folder for temporary files, which nobody else can open. `pkg/replay/drive.blood` has the requests. A bench without a window doesn’t wait for pictures, unless its script has a `shot`: like in a window, they come some frames later. Everything else without a window waits, so captures are complete. In the report of `--headless --bench`, `present` includes the wait for the GPU, a timer makes the gaps, and nothing was shown. Compare its CPU times only with those of other headless runs.

## Pictures

`./b pictures` draws every section of Miso UI and the stories of Pixelbook, light and dark, and compares them with `pictures/`. It needs no window and no permission, and takes seconds. The clock moves by the same step in every frame, so the same code gives the same pixels. For what changed it writes the approved picture, the new one and the changed pixels in red side by side to `build/pictures/NAME.diff.png`, and fails. What has no approved picture yet is only listed, with its picture in `build/pictures`. Look at them, then run it with `--approve`. Names limit both to those sections and stories. `build/miso_ui --headless --pictures --size 580x4600` draws the sections as wide as a window of 820 shows them, to look at and not to approve. A story outside the main ones, like `markdown`, is drawn when it is named.

The accent color is always blue. What macOS draws isn't in them: menus and the title bar. For those, use `./b review`.

## HUD

Each bar is the time since the last frame, up to 120 of them. The lines are one and two refreshes. Orange missed one refresh, red missed more. Green is the CPU time of the frame itself.

The table is the time from frame to frame, our CPU work and the GPU's. A frame is late when it comes more than a refresh after the last one while something moves or while events stream in, as in a scroll or a drag. After a pause, it's late when it answers its event later than a refresh. A pause of the hand isn't a gap.

When the HUD is off, the hooks in the engine are one branch each.

## Replays

One line is a time in seconds and an action. The start of `pkg/replay/script.blood` lists them. `press Send` clicks what VoiceOver calls "Send", so a replay survives a new layout. `side press Accounts` does it in the window beside the main one, and `side shot NAME` captures that window. `shot NAME` stops the app's clock while it captures, which gives sharp pictures from the middle of an animation. It captures twice and keeps the second picture, because macOS brings a covered window up to date only when somebody looks at it. `scripts/shot.sh` does the same.

`--bench` plays the script of its story or section in the `bench` folder of the app. Pixelbook has a general tour for stories without one, and Miso UI scrolls through its whole page when no section is named. The script stops after 14 s, also when it still waits for a page to settle. The report then says `cut_short`. With the rest around it, a bench window is gone after about 20 s.

## Report

Everything is in milliseconds. `frames.with_a_gap` says how many frames had one to follow. If it's 0, nothing moved and nothing was measured. `frames_with_too_much_work` counts frames whose CPU work alone took longer than a refresh. If gaps come without those, look at the GPU time or at what else the Mac is doing. `idle.frames` must be 0, also where a caret blinks: that sends the last frame again and isn't counted. Gaps count as over 8.3 or 16.7 ms when they are over by more than 1 ms. `gaps_timed_by` says how gaps were timed. `display` is when a frame was shown. macOS doesn't tell for a window that others cover, so `submission` is when the frame was handed over. That includes the app's own delays but not the window server's. A busy Mac causes gaps of its own: repeat a run before believing one.

## Review

A section that crashes or never opens doesn't stop the others. The sheet and the last lines name what is missing, and the command fails.

## Hot reload

A change takes about 2.5 s to show on a busy M-series Mac. The window, the page and its state stay. When `State` changes shape, only the page and theme stay. Changes to C code, to the fields of `Kept` in `pkg/replay/hot.blood` or to packages' settings need a restart. A change that doesn't compile prints the error and leaves the window as it was.

## Build times

`scripts/measure.py` times clean builds and builds after an edit. A busy Mac doubles them, so compare runs with a similar load.
