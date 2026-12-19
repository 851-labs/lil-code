# Lil Code preview packaging

Use a native Apple silicon Mac, Xcode with the macOS 26 SDK or later, stable Rust
and Python 3.9 or later. Start in the repository root. Run all release commands
only against reviewed code.

## Build a local preview

```sh
work=$(mktemp -d)
revision=$(git rev-parse HEAD)
python3 -B release/package.py --revision "$revision" --version 0.1.0 \
  --build 1 --previous-build 0 --output "$work/preview"
cat "$work/preview/manifest.json"
```

The result is an ad hoc signed `Lil Code.app` and a manifest in a new
directory outside the checkout. Choose an unsynced location such as the
temporary directory above. Do not distribute this app. Remove the temporary
directory once you've finished testing.

The command exports the named Git commit once. It uses that snapshot's
`server/Cargo.lock`, `macos/Package.resolved` and `macos/Scripts/build-app`.
It builds only Lil Code, checks for Sparkle 2.11.0 at the expected revision,
embeds the Rust helper at `Contents/Helpers/lil-code`, and starts that exact
helper against a disposable profile. Pixelbook stays independent.

Use three decimal components for the [marketing version](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleshortversionstring).
For the preview, use an [integer build number](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleversion)
that increases even when the marketing version changes. Each number has
one to nine digits without leading zeroes. Set `--previous-build` to zero
for a fresh chain, then to the last published build. The signed pipeline
also checks the live feed. The package manifest records the source commit,
versions, app and helper Mach-O UUIDs, final executable SHA-256 values and
public updater settings. Preserve it with its build for troubleshooting.

A normal local package omits all Sparkle settings. Only the staged release
path supplies `--feed-url` and `--public-ed-key` together. It enables
[signature checks before extraction](https://sparkle-project.org/documentation/customization/#security-settings)
and requires a signed feed identifying `com.dylanplayer.lil-code`. An
unconfigured app cannot enter the signing stage. See [Developer ID and
notarization](NOTARIZATION.md) and [signed update handoff](APPCAST.md).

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
