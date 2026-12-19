import base64
import os
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle
import helper


REVISION = "a" * 40
KEY = base64.b64encode(bytes(range(32))).decode()
FEED = "https://updates.invalid/preview/appcast.xml"
DISTRIBUTION = dict(CFBundleIdentifier=bundle.BUNDLE_ID, CFBundleExecutable="lil-code",
                    CFBundleName="Lil Code", CFBundleDisplayName="Lil Code",
                    CFBundlePackageType="APPL", LSMinimumSystemVersion=bundle.MINIMUM)


class InputTests(unittest.TestCase):
    def test_version_must_be_canonical_and_increase(self):
        bundle.validate_version(REVISION, "0.1.0", "1", "0")
        for revision, version, build, previous in [
                ("main", "0.1.0", "2", "1"), ("a" * 39, "0.1.0", "2", "1"),
                (REVISION, "0.1", "2", "1"), (REVISION, "0.1.0-beta", "2", "1"),
                (REVISION, "0.1.0", "2", "2"), (REVISION, "0.1.0", "1", "2"),
                (REVISION, "0.1.0", "01", "0"), (REVISION, "0.1.0", "1", "-1"),
                (REVISION, "0.1.0", "1", "0\n"), (REVISION, "0.1.0", "1", None)]:
            with self.subTest(version=version, build=build, previous=previous):
                with self.assertRaises(ValueError):
                    bundle.validate_version(revision, version, build, previous)

    def test_urls_are_canonical_https_and_isolate_test_hosts(self):
        bundle.validate_url("https://cdn.example.com/preview/appcast.xml")
        bundle.validate_url("https://cdn.example.com/", prefix=True)
        bundle.validate_url(FEED, rehearsal=True)
        for url in [
                FEED, None, "http://cdn.example.com/appcast.xml", "https://host.local/appcast.xml",
                "https://user@cdn.example.com/file", "https://example.com:443/file",
                "https://127.0.0.1/file", "https://example.com/?abc", "https://example.com/foo#bar",
                "https://example.com/a/../b", "https://example.com//foo", "https://example.com/%2E",
                "https://example.com/\nabc", "https://example.com/"]:
            with self.subTest(url=url), self.assertRaises(ValueError):
                bundle.validate_url(url)
        with self.assertRaises(ValueError):
            bundle.validate_url("https://example.com/live.xml", rehearsal=True)

    def test_public_key_and_feed_are_an_explicit_pair(self):
        self.assertEqual(bundle.update_settings(None, None), {})
        for url, key in [
                (None, KEY), (FEED, None), (FEED, ""), (FEED, KEY + "\n"),
                (FEED, base64.b64encode(bytes(32)).decode()), (FEED, KEY[:-1]),
                (FEED, base64.b64encode(bytes(range(33))).decode())]:
            with self.assertRaises(ValueError):
                bundle.update_settings(url, key)

    def test_distribution_only_before_assembly_signing_verification_or_updates(self):
        with tempfile.TemporaryDirectory() as directory, patch("subprocess.run") as run:
            base = Path(directory)
            keychain = base / "unused"
            keychain.touch()
            for name, changes in [
                    ("Lil Code Dev.app", {}),
                    (bundle.APP, dict(CFBundleIdentifier=bundle.BUNDLE_ID + ".dev")),
                    (bundle.APP, dict(CFBundleIdentifier=bundle.BUNDLE_ID + ".pixelbook")),
                    (bundle.APP, dict(CFBundleName="Lil Code Dev")),
                    (bundle.APP, dict(CFBundleDisplayName="Lil Code Dev")),
                    (bundle.APP, dict(CFBundleExecutable="lil-code-dev")),
                    (bundle.APP, dict(CFBundlePackageType="BNDL")),
                    (bundle.APP, dict(LSMinimumSystemVersion="16.0"))]:
                app = base / name
                path = app / "Contents/Info.plist"
                path.parent.mkdir(parents=True, exist_ok=True)
                original = plistlib.dumps(dict(DISTRIBUTION, **changes))
                path.write_bytes(original)
                with self.subTest(name=name, changes=changes):
                    with self.assertRaisesRegex(ValueError, "distribution"):
                        bundle.assemble(app, base / "helper", "0.1.0", REVISION, "0.1.0", "7", "0")
                    with self.assertRaisesRegex(ValueError, "distribution"):
                        bundle.configure_updates(app, FEED, KEY)
                    with self.assertRaisesRegex(ValueError, "distribution"):
                        bundle.sign(app, "A" * 40, keychain)
                    with self.assertRaisesRegex(ValueError, "distribution"):
                        bundle.verify(app)
                    self.assertEqual(path.read_bytes(), original)
                    self.assertFalse((app / bundle.HELPER).exists())
                    run.assert_not_called()

    def test_updates_never_follow_links_into_another_product(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            app = base / bundle.APP
            path = app / "Contents/Info.plist"
            path.parent.mkdir(parents=True)
            other = base / "other.plist"
            other.write_bytes(plistlib.dumps(DISTRIBUTION))
            for link in (os.link, os.symlink):
                link(other, path)
                with self.assertRaisesRegex(ValueError, "distribution"):
                    bundle.configure_updates(app, FEED, KEY)
                self.assertEqual(bundle.read_plist(other), DISTRIBUTION)
                path.unlink()

    def test_update_policy_cannot_override_local_settings(self):
        with tempfile.TemporaryDirectory() as directory:
            app = Path(directory) / bundle.APP
            path = app / "Contents/Info.plist"
            path.parent.mkdir(parents=True)
            info = dict(DISTRIBUTION, SUFeedURL=FEED)
            path.write_bytes(plistlib.dumps(info))
            with self.assertRaises(ValueError):
                bundle.configure_updates(app, FEED, KEY)
            self.assertEqual(bundle.read_plist(path), info)
            path.write_bytes(plistlib.dumps(DISTRIBUTION))
            bundle.configure_updates(app, FEED, KEY)
            result = bundle.read_plist(path)
            self.assertIs(result["SURequireFeedBundleIdentifier"], True)
            self.assertIs(result["SURequireSignedFeed"], True)
            self.assertIs(result["SUVerifyUpdateBeforeExtraction"], True)
            self.assertEqual(result["SUSignedFeedFailureExpirationInterval"], 0)
            self.assertIs(result["SUAllowsKeyRotationBeforeExtraction"], False)
            self.assertIs(result["SUAllowsPackageUpdates"], False)
            self.assertIs(result["SUAllowsAutomaticUpdates"], False)
            self.assertNotIn("SUEnableAutomaticChecks", result)

    def test_outputs_cannot_overwrite_or_follow_symlinks_into_checkout(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            alias = base / "checkout"
            alias.symlink_to(bundle.ROOT)
            dangling = base / "broken"
            dangling.symlink_to(base / "missing")
            for path in (base, alias / "output", dangling, base / "missing/output"):
                with self.assertRaises(ValueError):
                    bundle.check_output(path)
            self.assertEqual(bundle.check_output(base / "result"), base / "result")

    def test_helper_rejects_non_commits_and_never_inherits_signing_overrides(self):
        for name in ("HEAD", "--help", "a" * 8):
            with self.assertRaises(ValueError):
                helper.export_source(name, Path("."))
        with patch.dict(os.environ, APPLE_TEAM_ID="forbidden", OPENSSL_DIR="forbidden",
                        CARGO_TARGET_DIR="forbidden", RUSTFLAGS="forbidden"):
            env = helper.build_env(Path("."))
        self.assertNotIn("forbidden", env.values())
        self.assertEqual(env["MACOSX_DEPLOYMENT_TARGET"], "15.0")

    def test_bad_binary_stops_before_smoke(self):
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / "lil-code"
            binary.symlink_to("/usr/bin/true")
            with self.assertRaises(ValueError):
                bundle.inspect_binary(binary)
            with self.assertRaises(ValueError):
                helper.smoke(binary, "0.1.0")


if __name__ == "__main__":
    unittest.main()
