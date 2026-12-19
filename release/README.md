# Lil Code preview packaging

Use a native Apple silicon Mac, Xcode with the macOS 26 SDK or later, stable Rust
and Python 3.9 or later. Start in the repository root. Run all release commands
only against reviewed code.

## Check the helper in isolation

```sh
python3 -B -m unittest discover -s release
python3 -B release/helper.py --revision "$(git rev-parse HEAD)"
```

The helper command exports the commit into a temporary directory and builds
`lil-code` with the pinned Cargo lockfile and macOS 15.0 deployment target.
It checks for a native arm64 executable and system-only dependencies, then
starts the executable with a disposable profile and fresh passphrase. It makes
an authenticated `server.hello` request over loopback and waits for shutdown.
The profile and executable are removed on exit. No signing or service setup
is required.

## Check the bundle layout and signatures

The following test downloads the [SwiftPM distribution pinned by Sparkle
2.11.0](https://github.com/sparkle-project/Sparkle/blob/2.11.0/Package.swift),
verifies its SHA-256 before extraction, and creates two inert test executables.
It signs both executables and the framework's updater and XPC services ad hoc.
It checks the manifest and rejects a damaged helper and an unsafe link.

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 -B release/tools.py --output "$work/sparkle"
    SPARKLE_BIN="$work/sparkle/bin" python3 -B release/test_signatures.py -v
)
```

The release scripts follow [Apple's signing order](https://developer.apple.com/documentation/xcode/creating-distribution-signed-code-for-the-mac)
and [Sparkle's manual signing instructions](https://sparkle-project.org/documentation/sandboxing/#code-signing).
They preserve framework symlinks, sign each item inside out, and use deep
verification on the finished app. The official Sparkle license must accompany
the framework.
