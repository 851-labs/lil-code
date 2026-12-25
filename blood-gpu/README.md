# Miso on Metal

A prototype of the Mac client that draws every pixel of its content with Metal. macOS draws only what an app can't: window chrome, sidebar and inspector materials, Liquid Glass, context menus, file dialogs and alerts. Written in [Blood](https://github.com/anomalyco/blood). The Swift client in `macos/` is the reference for how things look at rest.

```sh
cd blood-gpu
./b pixelbook                       # build and run Pixelbook, the copy of the Swift one
./b pixelbook divider --light       # open one story
./b miso-ui                         # every control of the kit, live, on one long page
./b hot miso-ui                     # the same, loading every saved change; Pixelbook without a name
./b review                          # capture every section of it, dark, light and without glass
./b check                          # type-check everything
```

It needs Apple silicon, macOS 15 or later and Xcode's command line tools. Liquid Glass needs macOS 26; older versions get a blur. `MISO_GLASS_FALLBACK=1` shows that blur on any Mac. Nothing here has been run on macOS 15.

## What exists

Pixelbook has the window, navigation and 38 stories of the Swift Pixelbook. [docs/STORIES.md](docs/STORIES.md) explains how to write one.

Miso UI shows every control of the kit with all its states, and how glass, rows and cards move. Everything runs on samples: nothing talks to a server yet.

[docs/STRUCTURE.md](docs/STRUCTURE.md) says how the code is laid out and where new code goes. [docs/PLAN.md](docs/PLAN.md) explains the layers, the rules and the known limits, [docs/TOOLS.md](docs/TOOLS.md) captures, replays, the frame HUD and benchmarks. The compiler is in `.toolchain`, and its cache in `~/Library/Caches/miso-blood`, because Blood wants that outside the checkout. `pkg/ui` and `pkg/abi` are changed copies of Blood 0.0.23's packages, under its MIT license. `objc` and `mac` reach AppKit, `text` reads Markdown and highlights source, and `model` and `live` hold the conversations and the server connection.
