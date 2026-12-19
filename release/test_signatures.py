"""Exercise packaging with two inert Mach-O files, real codesign and stock Sparkle."""

import json
import os
import plistlib
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle


class SigningTests(unittest.TestCase):
    def test_signing_errors_use_only_fixed_categories(self):
        for diagnostic, expected in [
            ("unable to build chain to self-signed root\nerrSecInternalComponent", "chain is not trusted"),
            ("User interaction is not allowed", "Noninteractive keychain access"),
            ("errSecInternalComponent", "Security framework internal"),
            ("The timestamp service is not available", "Secure timestamping failed"),
            ("no identity found", "identity was not found"),
            ("resource fork, Finder information", "private temporary directory"),
            ("unknown diagnostic", "Unclassified signing error"),
        ]:
            message = f"/private/path ::warning::private content\n{diagnostic}"
            for stderr in (message, message.encode()):
                error = subprocess.CalledProcessError(1, ["codesign"], stderr=stderr)
                with self.subTest(diagnostic=diagnostic), patch("bundle.check_layout"), \
                        patch("subprocess.run", side_effect=error), self.assertRaisesRegex(ValueError, expected) as caught:
                    bundle.sign(Path("/private/path/test.app"))
                self.assertIn("Installer.xpc (status 1)", str(caught.exception))
                self.assertNotIn("/private", str(caught.exception))
                self.assertNotIn("warning", str(caught.exception))

    def test_copy_preserves_links_but_excludes_finder_metadata(self):
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "original"
            source.mkdir()
            payload = source / "payload"
            payload.write_text("fixture")
            (source / "alias").symlink_to("payload")
            subprocess.run(["/usr/bin/xattr", "-wx", "com.apple.FinderInfo",
                            (b"TEXTttxt" + bytes(24)).hex(), payload], check=True)
            copy = source.with_name("copy")
            bundle.copy_bundle(source, copy)
            self.assertTrue((copy / "alias").is_symlink())
            self.assertEqual((copy / "alias").read_text(), "fixture")
            self.assertIn(b"com.apple.FinderInfo", subprocess.check_output(["/usr/bin/xattr", payload]))
            self.assertNotIn(b"com.apple.FinderInfo",
                             subprocess.check_output(["/usr/bin/xattr", copy / "payload"]))

    def test_developer_id_requires_explicit_identity_and_isolated_keychain(self):
        with patch("bundle.check_layout"), patch("subprocess.run") as run:
            for identity in ("", "Developer ID", "A" * 40):
                with self.assertRaises(ValueError):
                    bundle.sign(Path("test.app"), identity, None)
            run.assert_not_called()
            with tempfile.TemporaryDirectory() as directory:
                keychain = Path(directory) / "fixture"
                keychain.touch()
                bundle.sign(Path("test.app"), "A" * 40, keychain)
            signed = [call.args[0] for call in run.call_args_list]
            self.assertEqual([args[-1].name for args in signed],
                             ["Installer.xpc", "Downloader.xpc", "Autoupdate", "Updater.app",
                              "Sparkle.framework", "lil-code", "test.app"])
            for args in signed:
                self.assertIn("--timestamp", args)
                self.assertIn("runtime", args)
                self.assertIn(keychain, args)
                self.assertNotIn("--deep", args)

    def test_missing_timestamp_or_hardened_runtime_fails_verification(self):
        for details in ("TeamIdentifier=TESTTEAM01\nTimestamp=t", "CodeDirectory runtime\nTimestamp=t",
                        "TeamIdentifier=TESTTEAM01\nCodeDirectory runtime"):
            result = subprocess.CompletedProcess([], 0, b"", details.encode())
            with patch("subprocess.run", return_value=result), self.assertRaises(ValueError):
                bundle.verify_signature(Path("test.app"), bundle.BUNDLE_ID, "TESTTEAM01")


@unittest.skipUnless(os.getenv("SPARKLE_BIN"), "Set SPARKLE_BIN to the Sparkle 2.11.0 bin directory")
class SignedBundle(unittest.TestCase):
    def test_real_nested_code_and_damage_detection(self):
        distribution = Path(os.environ["SPARKLE_BIN"]).resolve().parent
        framework = distribution / "Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework"
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            app = base / bundle.APP
            helper = base / "helper"
            (app / bundle.CLIENT).parent.mkdir(parents=True)
            (app / "Contents/Resources").mkdir()
            (app / "Contents/Frameworks").mkdir()
            bundle.copy_bundle(framework, app / bundle.FRAMEWORK)
            shutil.copyfile(distribution / "LICENSE", app / "Contents/Resources/Sparkle-LICENSE")
            info = dict(CFBundleName="Lil Code", CFBundleDisplayName="Lil Code", CFBundlePackageType="APPL",
                        CFBundleIdentifier=bundle.BUNDLE_ID, CFBundleExecutable="lil-code",
                        LSMinimumSystemVersion=bundle.MINIMUM)
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
            compile_c = ["xcrun", "--sdk", "macosx", "clang", "-x", "c", "-mmacosx-version-min=15.0"]
            subprocess.run([*compile_c, "-o", helper, "-"], input=b"int main(void){return 0;}", check=True)
            subprocess.run([*compile_c, "-F", framework.parent, "-framework", "Sparkle",
                            "-Wl,-rpath,@executable_path/../Frameworks", "-o", app / bundle.CLIENT, "-"],
                           input=b"int main(void){return 0;}", check=True)
            manifest = bundle.assemble(app, helper, "0.1.0", "a" * 40, "0.2.0", "2", "1")
            self.assertIsNone(manifest["feedURL"])
            self.assertEqual(manifest["build"], 2)
            path = base / "manifest.json"
            path.write_text(json.dumps(manifest))
            self.assertEqual(bundle.verify_package(base), manifest)
            path.write_text(json.dumps(dict(manifest, build=3)))
            with self.assertRaisesRegex(ValueError, "manifest"):
                bundle.verify_package(base)
            with (app / bundle.HELPER).open("ab") as stream:
                stream.write(b"damage")
            with self.assertRaises(subprocess.CalledProcessError):
                bundle.verify(app)
            outside = app / "Contents/Resources/untrusted"
            outside.symlink_to(base)
            with self.assertRaisesRegex(ValueError, "link"):
                bundle.sign(app)


if __name__ == "__main__":
    unittest.main()
