"""Reject stale, unsafe or unpinned package inputs before building."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import bundle
import package
import tools


class PackageInputs(unittest.TestCase):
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
