# Miso on Metal

Mac apps that draw every pixel of their content with Metal. macOS draws only what an app can't: window chrome, sidebar and inspector materials, Liquid Glass, context menus, file dialogs and alerts. Written in [Blood](https://github.com/anomalyco/blood).

```sh
cd blood-gpu
./b code [FOLDER]                   # Miso Code, on the files of a real folder
./b file-explorer                   # the File Explorer
./b git                             # Miso Git
./b pixelbook                       # Pixelbook, the pages of the chat
./b miso-ui                         # Miso UI, every control of the kit, live, on one long page
./b hot miso-ui                     # the same, loading every saved change; Pixelbook without a name
./b check                           # type-check everything
```

It needs Apple silicon, macOS 15 or later and Xcode's command line tools. Liquid Glass needs macOS 26; older versions get a blur. `MISO_GLASS_FALLBACK=1` shows that blur on any Mac. Nothing here has been run on macOS 15.

## What exists

| App | What it is | What it works on today |
|---|---|---|
| Miso Code | An editor for the files of one folder | Real files. It saves for real |
| File Explorer | Folders and files, with what the Finder does | Made-up files. Real ones only without a window, in a throwaway folder |
| Miso Git | A git repository, with Lazygit's panels and keys | A made-up repository |
| The chat with agents | It has no app of its own yet. Its pages are in Pixelbook | Samples: nothing talks to a server yet |

Two galleries go with them. Pixelbook has the pages of the chat as stories, and [docs/STORIES.md](docs/STORIES.md) explains how to write one. Miso UI shows every control of the kit with all its states, and how glass, rows and cards move.

[docs/STRUCTURE.md](docs/STRUCTURE.md) lists the packages, how the code is laid out and where new code goes. [docs/SERVICES.md](docs/SERVICES.md) explains how a screen gets its data, [docs/DESIGN.md](docs/DESIGN.md) how everything is drawn, the rules of the design and the known limits, and [docs/TOOLS.md](docs/TOOLS.md) tests, captures, replays, the frame HUD and benchmarks. The compiler is in `.toolchain`, and its cache in `~/Library/Caches/miso-blood`, because Blood wants that outside the checkout. `pkg/ui` and `pkg/abi` are changed copies of Blood 0.0.23's packages, under its MIT license.
