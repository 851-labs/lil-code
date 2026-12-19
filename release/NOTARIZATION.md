# Developer ID signing for Lil Code

Dispatching `sign-and-stage` in the manual Mac preview workflow starts
signing and submission to Apple once automated checks pass. There is no
additional reviewer step. Follow the [release instructions](README.md)
for branch protection, the signing environment and the exact commit.
Everyday builds and rehearsals need no Apple signing material.

The no-secret checks report the runner's Gatekeeper status. The signing job
checks its own runner before building, before opening a signing keychain,
and when assessing the disk image and app. Disabled or unknown status stops
the release. Each assessment requests a fresh machine-readable verdict from
`spctl`. An override, cached result or missing positive verdict fails verification.
None of these checks change the Mac's security settings.

## Configure the protected environment

Use a fresh GitHub-hosted Mac. Choose the [Developer ID Application certificate](https://developer.apple.com/help/account/certificates/create-developer-id-certificates)
for the team distributing Lil Code. Export that single identity with its private
key as a password-protected PKCS#12 file. Verify its fingerprint independently
in Keychain Access before dispatching the first build or rotating the identity.

| Variable | Scope | Value |
| --- | --- | --- |
| `APPLE_TEAM_ID` | Repository | Ten-character team ID used for signing and feed verification |
| `APPLE_CODESIGN_IDENTITY` | `mac-preview-signing` | Certificate SHA-1 fingerprint, 40 hexadecimal digits without separators |

Store the following secrets **only** in the `mac-preview-signing` environment.

| Environment secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE_BASE64` | Single-line base64 of the encrypted `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | Nonempty single-line password for that export |
| `APPLE_API_KEY_BASE64` | Single-line base64 of the App Store Connect team key `.p8` |
| `APPLE_API_KEY_ID` | Matching App Store Connect key ID |
| `APPLE_API_ISSUER_ID` | Matching team issuer UUID |

Choose the least privileged [team API key](https://developer.apple.com/help/app-store-connect/get-started/app-store-connect-api/)
that can notarize for this team. Team keys cover all apps in the account.
Store the original export and one-time key download in your organization's
secret manager. Base64 is reversible. Keep both files and their encodings out of
Git, logs, build artifacts and dispatch inputs. Revoke a compromised API key
immediately and follow Apple's [certificate guidance](https://developer.apple.com/help/account/certificates/certificates-overview/)
for a compromised Developer ID identity.

The repository variables `PREVIEW_FEED_URL` and `SPARKLE_PUBLIC_ED_KEY` must
match the reviewed package. Signing rejects an unconfigured package and
rehearsal domains. The signing, feed and encrypted handoff steps use the same
protected environment. Pass the Sparkle private key only to the feed step.

## What the signing job does

1. The job verifies the manual dispatch, protected main revision, package,
   feed and public key. It works on a copy of the app.
2. The hosted runner adds a temporary keychain to its search list so
   `codesign` can discover the issuer. If the export omits the intermediate,
   the script downloads it from [Apple PKI](https://www.apple.com/certificateauthority/)
   and checks its pinned SHA-256 before import. It verifies the selected leaf,
   intermediate and local code signing trust without adding a trusted root.
   The fingerprint, certificate type and team must match.
3. The script signs the nested Sparkle code, helper and app from the inside
   out with hardened runtime and timestamps. It signs the read-only UDZO
   disk image with a distinct identifier, removes the temporary keychain
   and restores the original search list before submitting to Apple.
4. Following [Apple's packaging guidance](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution),
   only the outer DMG is submitted. An accepted result is required for
   stapling. The job validates the ticket, image integrity, Developer ID and
   Gatekeeper assessments of the DMG and its mounted app. It compares that
   app with the signed copy.
5. A successful stage writes the final DMG and `manifest.json` with the
   submission UUID, team and SHA-256 of the **stapled** download. Preserve
   those exact bytes for the feed stage. This step publishes nothing.

If signing or verification fails, the job leaves no staged release. The runner
needs network access to Apple timestamping, [notarization and stapling services](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow).
After a timeout, Apple may still be processing the upload. Check the team's
`xcrun notarytool history`, `info` and `log` using authorized credentials
before retrying. Keep diagnostics private. A timeout or rejection never
qualifies an image for handoff.

## Rehearse without credentials

Run from the repository root on macOS with Xcode selected.

```sh
LIL_CODE_TEST_DMG=1 python3 -B release/test_notary.py -v
```

This creates, verifies, signs ad hoc, mounts read-only and detaches a small
local fixture. The credentialed operations use test doubles to exercise
failures and cleanup. Only a signing run can prove the real certificate,
keychain access, timestamps, Apple acceptance, stapling and Gatekeeper
assessments. Test the [first notarized download](REHEARSAL.md#first-notarized-download)
on a fresh Mac with Gatekeeper enabled. The [first signed upgrade](REHEARSAL.md#first-signed-upgrade)
requires two distinct Developer ID builds.
