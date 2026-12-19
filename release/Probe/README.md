# Offline Sparkle probe

Run from the repository root on Apple silicon with Xcode selected. The tools
download needs network access. The probe uses only that pinned distribution.

```sh
(
    set -eu
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    python3 -B release/tools.py --output "$work/sparkle"
    python3 -B release/Probe/check.py --sparkle-bin "$work/sparkle/bin" --ui
)
```

Omit `--ui` for a headless check. Both modes compile the actual `LilCodeUpdates`
sources into a temporary ad hoc AppKit host, generate disposable keys and
check five feeds with the [release signing code](../appcast.py). The archive
is inert data. No credentials or keychain entries are needed.

Run `--ui` in an active Mac session. The probe assigns a fresh preferences
domain and gives each case a temporary home. A sandbox blocks outbound IP
and writes under your home directory. A test-only URL protocol serves the pinned `.invalid` feed
and rejects other requests. The probe checks that the manual menu action
ignores a defaults override, offers build 2 without automatic installation,
and offers it again after **Skip This Version**. It checks the error alerts for
an unsigned feed, the wrong signing key, a different bundle identifier and an
HTTP archive. It never installs an update.

Use the [two-build rehearsal](../REHEARSAL.md) for real app and helper checks.
A clean Mac still needs a live HTTPS, Developer ID and Sparkle installation test.
