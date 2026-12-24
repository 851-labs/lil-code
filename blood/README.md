# Lil Code in Blood

A proof of concept: the macOS client written in [Blood](https://github.com/anomalyco/blood), drawing with AppKit through Objective-C bindings. There is no Swift here. The Swift client in `macos/` stays the reference.

```sh
cd blood
./b check                 # type-check everything
./b app                   # build and run the app
./b pixelbook             # build and run the component gallery
```

`b` installs the pinned compiler into `blood/.toolchain` the first time. Building needs Xcode's command line tools and Apple silicon.

[PLAN.md](PLAN.md) explains the packages and how to write a view. `objc/` is Blood's own Objective-C package, vendored under its MIT license because only a local package may read the receiver of a method. `mac/gen` is written by `scripts/bindings.sh` from the macOS SDK headers.
