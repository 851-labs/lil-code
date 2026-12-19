# LilCodeUpdates

Lil Code uses [Sparkle 2.11.0](https://github.com/sparkle-project/Sparkle/releases/tag/2.11.0)
for its AppKit update windows. Link this product only to the Lil Code executable.
Keep the controller alive for the application’s lifetime. Pixelbook and review
mode should never create a controller.

## App integration

```swift
let updates = UpdateController(
    prepareForInstall: { await lifecycle.prepareForInstall() },
    installationBlocker: { lifecycle.installationBlocker() },
    installationEnded: { lifecycle.endInstallationAttempt() })
updates.start()
applicationMenu.addItem(updates.makeMenuItem())
```

Call `start()` in `applicationDidFinishLaunching`. The command is disabled
when configuration is missing or invalid or Sparkle cannot start. A manual
check uses Sparkle’s standard progress, result and error windows. Sparkle asks
for permission to check periodically on the second launch. Its default interval
is one day. Users must approve installation.

All hooks run on the main actor. The first two return a short user-facing reason
to defer, or `nil` for success. A missing or uncertain service must return a
reason. Keep network and process work asynchronous.

- `prepareForInstall` runs after the user chooses **Install and Relaunch**.
  Preserve all drafts and the selected conversation. Check local turns,
  approvals and terminals. Revalidate the exact managed instance and require
  an atomic idle stop before replacing it. Leave external and remote services
  alone. Checks and ordinary quits never invoke this hook.
- `installationBlocker` rechecks the prepared state synchronously before
  releasing the install reply, at relaunch and on quit. Reject stale approval,
  a new draft, ongoing work or any loss of certainty.
- `installationEnded` releases the prepared windows when the update fails,
  is canceled or receives a late veto. It never approves a subsequent retry.
- Call `updates.canTerminate()` in `applicationShouldTerminate` and before
  closing the last window, while the models are still available. Return
  `.terminateCancel` or `false` if it refuses. Call this only for real quit or
  last-window close attempts. It can display an explanation or cancel a staged
  install. Force quit and machine failure bypass AppKit’s normal quit checks.

### Cancellation and retry

A [staged installer](https://github.com/sparkle-project/Sparkle/blob/2.11.0/Sparkle/SPUUserDriver.h)
can finish on quit even if its prompt was dismissed. A veto or a quit at
**Ready to Install** cancels the staged installer with Sparkle’s `.skip`
reply. This leaves the version eligible for future checks. Quit again after
cancellation to close the app. If Sparkle is resuming an existing installer
at the earlier update alert, cancellation there also skips that version for
scheduled checks. A [manual check](https://github.com/sparkle-project/Sparkle/blob/2.11.0/Sparkle/SPUUIBasedUpdateDriver.m)
clears skips and can offer the same version again.

If work changes after approval, the quit guard stays active while the installer
may still be waiting. Choose **Check for Updates…** to resume and retry or
cancel. When Sparkle starts a fresh feed check, the prior installer is gone and
the old veto clears. An idle transition never retries an install on its own.

## Packaging

Embed `Sparkle.framework` from the Swift build products in
`Contents/Frameworks` and add `@executable_path/../Frameworks` to the executable’s
runpaths. Preserve framework symlinks. Sign nested components before the
framework and the app. Include the license from the SwiftPM artifact at
`.build/artifacts/sparkle/Sparkle/LICENSE`. See the
[Sparkle distribution guide](https://sparkle-project.org/documentation/).

For an unconfigured development app omit all Sparkle keys. For a configured
release use bundle ID `com.dylanplayer.lil-code`, executable `lil-code`,
package type `APPL` and an increasing `CFBundleVersion`. Set these typed
[Info.plist options](https://sparkle-project.org/documentation/customization/)
before signing the app.

| Key | Value |
| --- | --- |
| `SUFeedURL` | A single HTTPS preview appcast URL without credentials, query or fragment |
| `SUPublicEDKey` | The base64-encoded 32-byte Ed25519 public key |
| `SURequireSignedFeed` | Boolean true |
| `SURequireFeedBundleIdentifier` | Boolean true |
| `SUVerifyUpdateBeforeExtraction` | Boolean true |
| `SUSignedFeedFailureExpirationInterval` | Number 0 |
| `SUAllowsKeyRotationBeforeExtraction` | Boolean false |
| `SUAllowsAutomaticUpdates` | Boolean false |
| `SUAllowsPackageUpdates` | Boolean false recommended |

Omit `SUEnableAutomaticChecks` to preserve the permission prompt.
Leave `SUAutomaticallyUpdate`, `SUEnableSystemProfiling` and `SUEnableJavaScript`
unset or false. Zero expiration disables Sparkle’s
[signature failure fallback](https://github.com/sparkle-project/Sparkle/blob/2.11.0/Sparkle/SUAppcastDriver.m).

Use one feed on the default channel. Omit `sparkle:channel` and put
`<sparkle:bundleIdentifier>com.dylanplayer.lil-code</sparkle:bundleIdentifier>`
inside `channel`. Use HTTPS for app archives and links. Sign the archive,
linked release notes and final feed with the [Sparkle tools](https://sparkle-project.org/documentation/publishing/).
Keep the private signing key out of the repository and application.

## Verification

Run `swift test` here. The tests exercise configuration, the AppKit command,
startup errors, Sparkle callbacks and the install and quit gates offline.
Release rehearsal should also check a signed staged app against its signed
feed and exercise a two-build upgrade with the real service lifecycle.
