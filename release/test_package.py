"""Reject stale, unsafe or unpinned package inputs before building."""

import json
import plistlib
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle
import package
import tools


class PackageInputs(unittest.TestCase):
    def test_review_runs_after_deleting_swift_scratch_and_before_exposing_a_package(self):
        def export(_, root):
            self.scratch = root
            (root / "macos/.build").mkdir(parents=True)

        def inspect(app, revision):
            self.assertEqual((app.name, revision), (bundle.APP, "a" * 40))
            self.assertFalse(self.scratch.exists())
            self.assertFalse(output.exists())
            self.assertTrue((app.parent / "manifest.json").is_file())
            raise ValueError("offscreen launch failed")

        with tempfile.TemporaryDirectory() as directory, patch("helper.export_source", export), \
                patch("package.verify_pin"), patch("helper.build_env", return_value={}), \
                patch("helper.build", return_value=(Path("helper"), "0.1.0")), \
                patch("subprocess.run"), patch("bundle.distribution_info"), patch("bundle.copy_bundle"), \
                patch("bundle.assemble", return_value={}), patch("bundle.verify_package", return_value={}), \
                patch("review.smoke", inspect), patch("helper.smoke") as smoke:
            output = Path(directory) / "result"
            with self.assertRaisesRegex(ValueError, "offscreen launch"):
                package.package("a" * 40, "0.1.0", "8", "0", output)
            smoke.assert_not_called()
            self.assertEqual(list(Path(directory).iterdir()), [])

    def test_build_requires_distribution_and_rejects_renamed_dev_before_copying(self):
        def build_app(command, *, cwd, env, check):
            self.assertEqual(command, [cwd / "Scripts/build-app", "lil-code", "--distribution"])
            self.assertTrue(check)
            path = cwd / ".build" / bundle.APP / "Contents/Info.plist"
            path.parent.mkdir(parents=True)
            path.write_bytes(plistlib.dumps(dict(CFBundleIdentifier=bundle.BUNDLE_ID + ".dev")))

        with tempfile.TemporaryDirectory() as directory, patch("helper.export_source"), \
                patch("package.verify_pin"), patch("helper.build_env", return_value={}), \
                patch("helper.build", return_value=(Path("helper"), "0.1.0")), \
                patch("subprocess.run", side_effect=build_app) as run, patch("bundle.copy_bundle") as copy:
            output = Path(directory) / "result"
            with self.assertRaisesRegex(ValueError, "distribution"):
                package.package("a" * 40, "0.1.0", "7", "0", output)
            run.assert_called_once()
            copy.assert_not_called()
            self.assertFalse(output.exists())

    def test_bad_release_inputs_stop_before_build(self):
        with tempfile.TemporaryDirectory() as directory, patch("helper.export_source") as export:
            inputs = dict(revision="a" * 40, version="0.1.0", build="1", previous_build="0",
                          output=Path(directory) / "out")
            for change in ({"revision": "HEAD"}, {"build": "0"}, {"version": "0.1"},
                           {"feed_url": "https://rehearsal.invalid/feed.xml"},
                           {"public_ed_key": "not-a-key"}, {"output": Path(directory)}):
                with self.assertRaises(ValueError):
                    package.package(**{**inputs, **change})
            export.assert_not_called()

    def test_sparkle_pin_and_zip_must_match_before_use(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            lock = bundle.ROOT / "macos/Package.resolved"
            data = json.loads(lock.read_bytes())
            pin = base / "Package.resolved"
            pin.write_text(json.dumps(data))
            package.verify_pin(base)
            next(pin for pin in data["pins"] if pin["identity"] == "sparkle")["state"]["revision"] = "a" * 40
            pin.write_text(json.dumps(data))
            with self.assertRaises(ValueError):
                package.verify_pin(base)
            with patch("subprocess.run") as run, patch("bundle.sha256", return_value="bad"):
                with self.assertRaises(ValueError):
                    tools.download(base / "tools")
                self.assertEqual(run.call_count, 1)
                self.assertFalse((base / "tools").exists())


if __name__ == "__main__":
    unittest.main()
