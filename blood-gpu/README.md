# Lil Code on Metal

A prototype of the Mac client that draws every pixel of its content with Metal. macOS draws only what an app can't: window chrome, sidebar and inspector materials, Liquid Glass, context menus, file dialogs and alerts. Written in [Blood](https://github.com/anomalyco/blood). The Swift client in `macos/` is the reference for how things look at rest.

```sh
cd blood-gpu
./b playground                      # build and run the gallery
./b playground --page composer --light
./b hot                            # the same, loading every saved change
./b review                         # capture every page, dark, light and without glass
./b check                          # type-check everything
```

It needs Apple silicon, macOS 15 or later and Xcode's command line tools. Liquid Glass needs macOS 26; older versions get a blur. `LIL_GLASS_FALLBACK=1` shows that blur on any Mac. Nothing here has been run on macOS 15.

## What exists

The gallery has eight pages: Materials, Controls, Menus, Composer, Transcript, Motion, Morph and Scrolling. Morph is Lil Code's whole window with sample threads and a make-believe agent: sidebar, conversation, composer and inspector, with a menu bar and shortcuts of its own. Nothing talks to a server yet, and nothing is saved.

[docs/PLAN.md](docs/PLAN.md) explains the layers, the rules and the known limits, [docs/TOOLS.md](docs/TOOLS.md) captures, replays, the frame HUD and benchmarks. `pkg/ui` and `pkg/abi` are changed copies of Blood 0.0.22's packages, under its MIT license. `objc` and `mac` reach AppKit, `text` reads Markdown and highlights source, and `model` and `live` hold the conversations and the server connection.
