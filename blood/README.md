# Lil Code in Blood

A proof of concept: the macOS client written in [Blood](https://github.com/anomalyco/blood), drawing with AppKit through Objective-C bindings. There is no Swift here. The Swift client in `macos/` stays the reference.

```sh
cd blood
./b check                 # type-check everything
./b app --simulate        # run the app with sample conversations
./b app                   # run it on its own local server (see below)
./b pixelbook             # build and run the component gallery
```

`./b app` uses its own folder, `~/Library/Application Support/Lil Code Blood`, and needs a current server program. To try it with nothing of yours, name both:

```sh
cargo build --manifest-path ../server/Cargo.toml
export LIL_CODE_HELPER="$PWD/../server/target/debug/lil-code"
export LIL_CODE_BLOOD_FOLDER="$(cd "$(mktemp -d)" && pwd -P)"
./b app
# After quitting: stop this folder's server and delete the folder.
kill $(lsof -t +D "$LIL_CODE_BLOOD_FOLDER"); rm -rf "$LIL_CODE_BLOOD_FOLDER"
```

Projects, drafts, keys and the server's data stay in that folder. A subscription doesn't: Codex and Claude Code keep their sign-in in your home folder, and connecting one lets this server use it.

`b` installs the pinned compiler into `blood/.toolchain` the first time. Building needs Xcode's command line tools and Apple silicon.

[docs/PLAN.md](docs/PLAN.md) explains the packages and how to write a view. `pkg/objc/` is Blood's own Objective-C package, vendored under its MIT license because only a local package may read the receiver of a method. `pkg/mac/gen` is written by `scripts/bindings.sh` from the macOS SDK headers.

## How it compares

Debug builds on an M4 Max on 23 December 2026, while other work was running. An edit adds one function.

| | Blood | Swift | Rune |
|---|---|---|---|
| Clean build | 10.8 s | 45.5 s | 81 to 100 s |
| Type check after an edit | 0.8 s | | 0.7 s |
| Build after editing a view | 1.2 s | 4.2 s | 1.9 s |
| Build after editing a shared control or the core | 1.2 s | 4.5 s | 2.0 s |

The builds don't do equal work. Swift compiles its highlighting grammars and Rune compiles its whole renderer, and each app covers slightly different features. `scripts/measure.py` repeats the Blood column.

Every state that `./b app --review` draws is identical to the Swift app's drawing.
