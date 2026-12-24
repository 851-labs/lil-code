# Rehearse a Lil Code upgrade

Run from the repository root on Apple silicon with an active macOS session.
Use the [packaging prerequisites](README.md) and reviewed source revisions.
The script executes both installed apps and their helpers. An ad hoc signature
alone cannot establish who produced a package.

**The rehearsal performs a local bundle swap.** The script waits for an
authenticated idle stop, then moves the verified second app into the temporary
installation path. It never asks Sparkle to install. The
[app entry point](../macos/Sources/LilCodeApp/main.swift) leaves updates
off in review mode. Regular launches check the live workspace before
installing an update.

## Run two builds

The commands below package one commit twice to isolate the build-number
change. For two revisions that share a data format, set `next` to the
reviewed second commit. Also test [separate profiles](#separate-profiles)
when crossing the build 8 boundary.
The two temporary packages must have no feed URL or public key. No signing
credentials are needed.

```sh
(
    set -eu
    first=$(git rev-parse HEAD)
    next=$first
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 -B release/tools.py --output "$work/sparkle"
    export SPARKLE_BIN="$work/sparkle/bin"
    LIL_CODE_TEST_DMG=1 python3 -B -m unittest discover -s release
    python3 -B release/Probe/check.py --sparkle-bin "$SPARKLE_BIN"
    python3 -B release/package.py --revision "$first" --version 0.1.0 \
        --build 1 --previous-build 0 --output "$work/one"
    python3 -B release/package.py --revision "$next" --version 0.1.0 \
        --build 2 --previous-build 1 --output "$work/two"
    python3 -B release/check_client.py --revision "$next" --package "$work/two"
    python3 -B release/rehearse.py --first "$work/one" --second "$work/two" \
        --sparkle-bin "$SPARKLE_BIN"
    older="$work/one/Lil Code.app/Contents/Helpers/lil-code"
    current="$work/two/Lil Code.app/Contents/Helpers/lil-code"
    if ! cmp -s "$older" "$current"
    then
        python3 -IB server/crates/cli/tests/system/mac_upgrade.py \
            --older "$older" --current "$current"
    fi
)
```

The build and tool downloads can use the network. The rehearsal uses local
disk images, an in-memory test key, an `.invalid` feed and a disposable
loopback profile. Only temporary app copies receive that key's public half.
The appcast stage receives the private seed through a pipe. No feed is published.

1. Check both manifests and ad hoc signatures. Copy each app into its own disk
   image. Verify the first signed feed and image, mount read-only and copy into
   a temporary Applications directory. Launch the installed app in offscreen
   `--review` mode. The sandbox blocks outbound IP and writes under the
   real home directory during this app check.
2. Start the installed helper from `Contents/Helpers/lil-code`. Compare
   `service discover`, authenticated reuse and `server.hello`. While this
   instance is running, flip one byte in a copy of the new download. The
   upstream Sparkle verifier must accept the signed feed and intact image,
   then reject the damaged signature. The handoff must reject the changed
   digest and preserve the previous feed. Verify the intact image before
   proceeding.
3. Run the deterministic agent. An active turn, a pending approval and a live
   terminal must each block shutdown and survive reattachment. Cancel the
   active turn, deny the demo request and confirm the shell still answers
   before closing it.
4. Stop the idle instance and wait for the profile lock to clear. Install and
   launch the second app at the same path. Require a new instance on the same
   device. The previous instance ID must fail to stop it. Compare project and
   thread snapshots before and after replaying the exact original request IDs.
   Both receipts and history must be unchanged.

If the helper bytes differ, the final command also runs the
[server upgrade test](../server/crates/cli/tests/system/mac_upgrade.py).
It checks scoped HTTP readers and event streams across a planned install
and an unexpected helper replacement during active work.

## Separate profiles

Build 8 and the next preview use different data formats. The new helper
cannot infer billing or permissions for existing conversations. On a test
Mac, extract both verified apps into separate temporary directories. Point
`old_app` and `new_app` at those copies. Run the following additional check
with their exact bundled helpers.

```sh
python3 -B release/check_profiles.py \
    --older "$old_app/Contents/Helpers/lil-code" \
    --current "$new_app/Contents/Helpers/lil-code"
```

The check creates two temporary homes. It exercises active work, a pending
approval and a terminal in each, then stops the services cleanly. Each
helper must refuse the other database without changing it. Reopening with
the original helper must restore the same identity and history, including
the denied request. Replaying requests must leave history unchanged.
Use the same-format rehearsal above to test an in-place service restart.

## Check the live client

The manual **Mac preview** workflow runs `check_client.py` after packaging in
`rehearse` mode. To repeat this check locally, use the final command in
[Build a local preview](README.md#build-a-local-preview). The two-build
sequence above runs it against the second package before the swap.
For a historical package, run the checker from that package's reviewed
commit so it requires the tests available for that build.

The check verifies the ad hoc signatures, manifest and reviewed commit.
It exports that revision into a temporary directory, requires both Swift
lockfiles and runs the tests serially with a private home. SwiftPM can fetch
the pinned dependencies. `LilCodeLiveTests` receives `LIL_CODE_TEST_HELPER`
set to the absolute path of the package's `Contents/Helpers/lil-code`.
Disposable profiles, in-memory credentials and local provider fixtures
exercise service reuse, reconnect, cancellation, approvals and permission
changes without a real account or provider request. Get Started must open
one focused editor with no accounts, tools or projects. Reopening the app
must skip welcome, even before the first connection. The harness picker
must require a verified account before sending. The sidebar combines titles,
and opening one must recheck its original account and project. Choosing
**Add Project** in the folder picker must open the project immediately with
file access off. Cancelling must leave the draft intact. The suite checks
explicit access changes, stale sends, retries, draft isolation and separate
API billing. The sign-in checks reject untrusted executables and cancel an
inert child process. Replacing a selected folder before registration must
prevent the replacement from being registered.

`SubscriptionProjectTests` requires four separate trusted project results.
The packaged helper runs the ChatGPT flow with an inert Codex executable
in a local checkout and a new worktree. Both tests exercise approvals,
patch review and draft recovery. The worktree test also checks that the
marker file in the original checkout stays unchanged.

On macOS the helper must refuse the unsigned Claude Code fixture. It
grants Keychain access only to the official signed Claude Code executable.
A scripted server exercises the successful Claude Code flow in the Mac client.

For release, also record successful [authorized project runs](../server/crates/cli/tests/system/live_projects.py)
with real ChatGPT and Claude Code subscriptions, including the signed
Claude Code executable on macOS. The offline suite cannot establish this.

The required `WindowFlowTests` drive offscreen AppKit windows against that
service. They check four windows sharing server IDs, fast repeated sends,
typing during submission, saved patch review and reopening a conversation
with its unsent draft. `InstallSafetyTests` checks that turns, approvals
and another client's terminal survive a refused update. It also checks
idle shutdown, saving all four drafts, revoked access and keeping an
externally managed service running. `ApplicationFlowTests` checks the
update menu, shared reconnect and the last-window quit guard. It also
selects a fixture account in Settings, edits a disposable project and
reopens the saved thread and draft without repeating the turn.

The required `InstallationTests` check that Lil Code and Lil Code Dev have
separate profiles, menus, defaults, selections, drafts and service credentials.
They also check that the new production profile leaves the 0.1.0 profile
intact and that returning users see the reconnect notice only on first launch.
Two instances of the packaged helper must reconnect and restart independently.
Each isolated Dev preview must have its own profile. The Dev app must
never construct an updater.

`LilCodeClientTests` checks native text selection, line spacing, streaming
tables, scrolling and New Thread. It runs without an attached helper.

`LilCodeUpdatesTests` runs separately with a fake updater. It requires
unconfigured builds, Dev and Pixelbook to stay offline. It also covers busy
and late vetoes, quit, releasing prepared windows after cancellation and
an explicit retry.

Swift can report success after skipping opt-in integration tests. The
command checks Swift's XML reports and fails the rehearsal if any required
case was skipped or missing. Only summaries and failure names go to the log.

Packaging and both temporary installs run the real `--review` client
offscreen with a mock conversation. ImageIO checks all required screenshots,
including a draft, the account list and streaming. Packaging removes SwiftPM
scratch first so a missing resource cannot load from the build directory.

The [Sparkle probe](Probe/README.md) builds an isolated AppKit host alongside
five local feed fixtures. On a Mac reserved for UI testing, add `--ui` to
the probe command to exercise update discovery, skipping a version, manual
recheck and rejection of unsafe feeds. This check never installs an archive.

## Recorded local run

On an Apple silicon Mac with macOS 27.2.1 and Xcode 27.3, the commands
above passed for Lil Code 0.1.0 builds 1 and 2 at
[`23ffd06`](https://github.com/851-labs/lil-code/commit/23ffd06d51a9e27edb65b691d735c564ef4e802d).
To repeat it, use a separate checkout of that commit and its own release
scripts. It predates the distribution build flag and live client tests.
For that historical run only, use the mock tests and
`swift test --package-path macos/Packages/LilCodeUpdates --force-resolved-versions --no-parallel`
in place of `check_client.py`.

Both copies launched offscreen from their mounted-image installs. The two
helpers were byte-identical, so this run exercised the same-source path.

Sparkle rejected the modified image and the prior feed stayed intact. All
three busy states blocked shutdown. After cancellation, denial and closing
the shell, the idle swap preserved the device, project, two transcripts and
five request receipts. Replaying those requests left history unchanged.
The 21 selected client tests and 14 updater tests also passed.

## First notarized download

Use `previous_build=0` only for the first published build. Verify the
[encrypted handoff](README.md#retrieve-the-handoff), including the DMG's
stapled ticket, Developer ID team, Gatekeeper verdicts, manifest and both
Sparkle signatures. Keep the candidate feed private during installation tests.

1. Run the offline two-build rehearsal above. It checks helper replacement,
   damaged downloads and recovery during a scripted bundle swap. It uses ad
   hoc signatures and cannot establish a real Sparkle upgrade.
2. Follow [Apple's Gatekeeper test](https://developer.apple.com/forums/thread/130560)
   on a fresh Apple silicon Mac or restored VM with assessments enabled
   and the standard [App Store and identified developers policy](https://support.apple.com/en-us/102445).
   Download the exact notarized inner DMG with a browser that preserves
   quarantine. Compare its SHA-256 with the verified manifest. Disconnect
   that test machine before opening the image to exercise offline stapling.
3. Open the DMG in Finder so [Gatekeeper sees its ticket](https://developer.apple.com/forums/thread/741219).
   A direct `hdiutil attach` can skip that check. Copy the app to Applications
   and launch normally. Confirm Gatekeeper permits it without an override
   and the installed app starts
   its own `Contents/Helpers/lil-code` on a fresh profile. Check the installed
   app and helper signatures, team and executable hashes against the manifest.
   A guest with assessments disabled can test functionality only.
4. Record the revision, build, macOS version, image digest and results.
   Complete the [HTTPS read-back](APPCAST.md#verify-the-download-before-releasing-the-feed)
   before publishing the feed. The DMG must be available and the feed URL
   must still return HTTP 404.

## First signed upgrade

Keep **851-4741** open for the first upgrade. Before publishing that update,
test the previous and candidate Developer ID builds on a clean test account.
Both must be notarized and use the same app identifier, team and Sparkle public
key. The candidate's previous build must match the last published build.

- Use an isolated HTTPS feed and the real Sparkle UI. A damaged update must
  leave the installed version and profile usable. Cancel an offered update
  and confirm that reopening the app does not install it silently.
- With a draft present, exercise each busy condition separately. Check the
  refusal, reconnect, retained text and selection. Cancel or finish the turn,
  answer the approval, then close the terminal. Confirm an explicit idle
  retry installs once and relaunches. For compatible builds, confirm the
  same device, transcript and unsent draft return without a second submission
  or approval.
- For the upgrade from 0.1.0, verify the profile notice in the update window
  and again on first launch. Confirm the new app starts separately. Reinstall
  0.1.0 on that test Mac and verify its original device, transcript, selection
  and unsent draft return without resubmission. Reopen the new version and
  verify its own work is intact.
- Record both source commit IDs, build numbers, macOS version, commands and
  pass or fail results. Keep private profiles, credentials, terminal output
  and signing material out of the record.
