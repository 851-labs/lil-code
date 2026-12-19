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
python3 -B release/check_client.py --revision "$revision" --package "$work/preview"
```

The result is an ad hoc signed `Lil Code.app` and a manifest in a new
directory outside the checkout. Choose an unsynced location such as the
temporary directory above. Do not distribute this app. Remove the temporary
directory once you've finished testing.

The command exports the named Git commit once. It uses that snapshot's
`server/Cargo.lock`, `macos/Package.resolved` and `macos/Scripts/build-app lil-code --distribution`.
It builds only Lil Code, checks for Sparkle 2.11.0 at the expected revision,
embeds the Rust helper at `Contents/Helpers/lil-code`, and deletes the build
tree before launching the staged app. The offscreen `--review` check requires
fresh, distinct, nonblank PNGs for all 17 required AppKit views. It runs with
a temporary home and outbound IP blocked. No screen capture permission is
needed. Packaging also starts the embedded helper against a disposable
profile. Both checks must pass before Developer ID signing. The final
command runs the [live client and updater tests](REHEARSAL.md#check-the-live-client)
against the same revision with the packaged executable.

Only `Lil Code.app` with the distribution identity `com.dylanplayer.lil-code`
can be packaged, signed or configured for updates. The build command has no
fallback to the local Dev target. To reproduce an older commit that predates
`--distribution`, use its own release scripts in a separate checkout.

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

## Rehearse an upgrade

Run the [two-build rehearsal](REHEARSAL.md) for offscreen app launches,
signed local disk images, a damaged download and a safe helper replacement.
The [optional AppKit probe](Probe/README.md) checks Sparkle's actual manual
update prompt and its rejection of unsafe feeds. Both use disposable keys.
For the first release, verify the [first notarized download](REHEARSAL.md#first-notarized-download).
When a second signed build is available, test the [first signed upgrade](REHEARSAL.md#first-signed-upgrade)
before publishing its feed.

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

## Stage a preview in GitHub Actions

The [Mac preview workflow](../.github/workflows/mac-preview.yml) accepts
manual dispatches on `main`. It has read-only repository access. It creates
no Git tags, releases or deployments and has no publishing credentials.
Every run requires the full reviewed commit ID at dispatch, a three-part
version, a build number and the previous published build number.

- **rehearse** is the default. It runs the offline checks and packages the
  requested build with updates disabled. It tests the live client against
  the embedded helper and checks Sparkle's installation guards. It uses no
  secrets or protected environment and uploads nothing.
- **sign-and-stage** signs the app, submits the DMG to Apple for
  notarization and signs the update feed. Check the commit, version and
  previous release record before dispatch. Once the automated checks pass,
  signing starts on a fresh GitHub-hosted Apple silicon Mac without a
  reviewer step. The workflow stages a private artifact. The release
  operator can publish after the technical checks below pass.

### Owner setup before signing

1. Protect `main` against deletion and force pushes. Keep the repository's
   tested direct push workflow. Allow GitHub-hosted macOS runners and the
   pinned checkout and upload-artifact actions with `contents: read`.
2. Create the [protected environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/control-deployments)
   `mac-preview-signing`. Restrict it to the `main` branch and leave required
   reviewers unset. The workflow sets `deployment: false` to use the
   environment without creating a deployment record.
3. Set repository variables `APPLE_TEAM_ID`, `PREVIEW_FEED_URL`,
   `PREVIEW_DOWNLOAD_PREFIX` and `SPARKLE_PUBLIC_ED_KEY`. Provision the
   HTTPS feed and immutable downloads as described in [APPCAST.md](APPCAST.md).
   Confirm the preview signing key backup before the first dispatch.
4. Set environment variable `APPLE_CODESIGN_IDENTITY` to the reviewed
   certificate fingerprint. Store the five [Apple secrets](NOTARIZATION.md)
   and `SPARKLE_PRIVATE_ED_KEY` only in this protected environment. Each
   signing step receives its own credentials. Keep runner debug tracing off.
5. Generate a random 32-byte handoff password in a secrets manager. Store its
   64 lowercase hex digits in the environment secret `PREVIEW_ARTIFACT_PASSWORD`.
   Give the release operator private access to it. Never put credentials or
   private keys in dispatch inputs.

The signed job checks the current feed before building. It verifies the
package against the reviewed inputs, uses a temporary signing keychain, then
checks notarization, stapling and Gatekeeper before signing the candidate.
Intermediate files stay on this one temporary runner.

### Retrieve the handoff

GitHub [workflow artifacts](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts)
are readable by people with repository read access. This repository is
public. Only the **encrypted** outer `Lil-Code-Handoff.dmg` is retained,
for one day. The workflow verifies AES-256 disk image creation and checks
that the password opens it. Keep the password private even after expiration.

Download the encrypted artifact from the successful run. Verify the
downloaded ZIP against the [Actions artifact digest](https://github.com/actions/upload-artifact#outputs)
before extracting `Lil-Code-Handoff.dmg`. Use a private directory outside the checkout on a
trusted Mac with Gatekeeper enabled. Supply the same public settings and
revision, version and build numbers as the dispatch. Pipe the handoff
password directly from the secret manager to standard input. The example
uses [1Password CLI](https://developer.1password.com/docs/cli/reference/commands/read/)
with a secret reference in `$handoff_reference`. Keep tracing
off and never put the password in arguments, environment variables or logs.

```sh
set +x
set -euo pipefail
op read --no-newline "$handoff_reference" 2>/dev/null | \
  python3 -B release/open_handoff.py --image "$encrypted" --output "$stage" \
    --revision "$revision" --version "$version" --build "$build" \
    --previous-build "$previous_build" --team-id "$APPLE_TEAM_ID" \
    --feed-url "$PREVIEW_FEED_URL" --download-prefix "$PREVIEW_DOWNLOAD_PREFIX" \
    --public-key "$SPARKLE_PUBLIC_ED_KEY"
```

The command requires piped input and a new output directory. It checks
the encrypted image read-only, verifies both Sparkle signatures, then
checks the Developer ID team, notarization ticket, Gatekeeper assessments,
mounted app and manifest. A successful check writes the private
`candidate.xml`, `manifest.json` and **inner** DMG. Only the inner DMG goes
to the printed enclosure URL. Follow the [HTTPS read-back and feed handoff](APPCAST.md#verify-the-download-before-releasing-the-feed)
before making the signed feed available. Archive the exact released bytes
and records privately. Never publish the outer image.
