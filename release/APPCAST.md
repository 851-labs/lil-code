# Signed Lil Code preview feed

One HTTPS feed serves the default Sparkle channel. It advertises one complete
Apple silicon DMG for macOS 15 or later. The feed binds the update to
`com.dylanplayer.lil-code`, the configured URL and the preceding build number.
Sparkle signs both the final DMG and the XML. No command here publishes files.

## Keys and trust

Use [Sparkle 2.11.0](https://github.com/sparkle-project/Sparkle/releases/tag/2.11.0).
The [SwiftPM manifest](https://github.com/sparkle-project/Sparkle/blob/2.11.0/Package.swift)
pins the archive checksum. Fetch the tools outside the repository.

```sh
work=$(mktemp -d)
python3 -B release/tools.py --output "$work/sparkle"
export SPARKLE_BIN="$work/sparkle/bin"
```

The staging script also checks the exact `sign_update` binary before passing
it any private input.

On a dedicated signing Mac, an authorized custodian can create a Lil Code key
once with `"$SPARKLE_BIN/generate_keys" --account lil-code-preview`. Record the
public key printed by `generate_keys --account lil-code-preview -p`. Use
Sparkle's [key export and import instructions](https://sparkle-project.org/documentation/#eddsa-ed25519-signatures)
to back up the private key directly to encrypted offline storage with restricted
access. Keep a second independently protected copy. Test restoration in an
isolated keychain and compare the public key with the released app.

Configure repository variables `SPARKLE_PUBLIC_ED_KEY`, `APPLE_TEAM_ID`,
`PREVIEW_FEED_URL` and `PREVIEW_DOWNLOAD_PREFIX`. Use a stable HTTPS feed URL
and a stable HTTPS directory ending in `/`. Both must use public DNS names
without credentials, custom ports, queries or fragments. The download host
must support immutable objects and direct GETs without redirects.

Store only the modern Sparkle export, a single base64-encoded 32-byte seed,
in the protected `mac-preview-signing` environment secret
`SPARKLE_PRIVATE_ED_KEY`. Expose it only to the feed signing step and keep it
off the download host. Never put it in arguments, logs, artifacts or the checkout.
Staging passes the seed on stdin to `sign_update --ed-key-file -`. Handoff
uses [CryptoKit](https://developer.apple.com/documentation/cryptokit/curve25519/signing/publickey)
with the independently configured public key and needs no signing material.

## Stage one reviewed build

Build 9 starts a separate profile. Keep the signed, plain-text notice and
[`minimumAutoupdateVersion`](https://sparkle-project.org/documentation/publishing/)
on every subsequent offer. The feed contains just one item, so a Mac still
on 0.1.0 can jump directly to a later preview. Verify that the update window
explains the fresh start and how to return to 0.1.0 before choosing Install.
Keep its original download available. The original build 8 feed has neither
field and must still verify byte for byte.

The manual preview workflow stages a signed candidate after notarization.
The equivalent command below assumes the protected signing environment, an
extracted signed package in `$signed` containing `manifest.json` and the
stapled DMG, and fresh output paths outside the repository.

```sh
set +x
printf '%s\n' "$SPARKLE_PRIVATE_ED_KEY" |
  env -u SPARKLE_PRIVATE_ED_KEY python3 -B release/appcast.py stage \
    --package "$signed" --sparkle-bin "$SPARKLE_BIN" --team-id "$APPLE_TEAM_ID" \
    --public-key "$SPARKLE_PUBLIC_ED_KEY" --feed-url "$PREVIEW_FEED_URL" \
    --download-prefix "$PREVIEW_DOWNLOAD_PREFIX" --previous-live --output "$stage"
```

For the first release alone, replace `--previous-live` with `--first`. This
requires a previous build of zero and an HTTP 404 at the feed URL. Otherwise
the signed live feed must exactly match the previous build recorded in the
app. Compare that number with the release archive before dispatch.
Never reset the sequence to recover from a missing feed.

Staging validates the disk image, Developer ID team, mounted app and manifest.
The app must already contain the expected Sparkle public key, feed URL and
strict update settings. It checks both signatures against that public key and
writes the unchanged DMG, checked `manifest.json` and `candidate.xml` together
only after success. Keep the workflow artifact encrypted until it is needed
for [local verification](README.md#retrieve-the-handoff).

## Verify the download before releasing the feed

1. Keep `candidate.xml` private. Once the local checks pass, the release
   operator can place the inner DMG at the signed URL. Its path is
   `<prefix><sha256>/Lil-Code-<version>-<build>-arm64.dmg`. Refuse overwrites.
2. Run the following read-only network check with the configured public settings.
   It fetches the signed URL, verifies length, SHA-256 and Ed25519 signature,
   then checks the live feed again to catch concurrent releases.

   ```sh
   python3 -B release/appcast.py handoff \
     --stage "$stage" --public-key "$SPARKLE_PUBLIC_ED_KEY" \
     --feed-url "$PREVIEW_FEED_URL" --download-prefix "$PREVIEW_DOWNLOAD_PREFIX" \
     --output "$handoff"
   ```

3. After the network check passes, publish `$handoff/appcast.xml`.
   Preserve its exact bytes. Use a conditional write against the
   previous object version, or create-only for the initial release. If the
   object changed, stop and check the active build. Do not format the XML,
   inject release notes or let a CDN rewrite it.
4. Archive each released DMG, manifest, notarization record, exact signed feed,
   public key, tool checksums, revision and publication receipt by build.
   Retain previously referenced downloads. A failed check leaves earlier
   outputs untouched.

## Recovery and offline checks

Restore a damaged feed from the archived bytes for its last published build.
To undo an application change, ship a corrected build with a higher number.
If a backup key can be restored, verify its public key before resuming.
If the private key is lost or compromised, halt publication. This preview
requires signed feeds, disables the time-based fallback and disallows key
rotation before extraction. Plan a separately authenticated, Developer ID
signed and notarized manual reinstall with a new public key and feed URL.
Explain how to verify that download independently. Do not silently substitute
a key on the old feed.

Run the signing tests without a keychain, credentials or a live server.

```sh
SPARKLE_BIN="$SPARKLE_BIN" python3 -B -m unittest discover -s release -p test_appcast.py
```

These tests use disposable keys, two numbered archive fixtures, the official
[Sparkle signing and verification tools](https://sparkle-project.org/documentation/publishing/)
and simulated network responses. An offline package rehearsal uses
`stage --rehearsal` with `--first` then `--previous PATH` and
`handoff --rehearsal-download PATH`. Both URL hosts must end in `.invalid`.
Only disposable copies get the test key and feed. Ordinary development builds
without update settings cannot be staged.
