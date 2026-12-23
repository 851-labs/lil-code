"""Refuse false positives when checking an incompatible profile."""

from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import patch

import check_profiles


class ProfileTests(unittest.TestCase):
    @patch("check_profiles.subprocess.run")
    def test_require_the_expected_refusal_and_an_unchanged_database(self, run):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            profile = home / "profile"
            profile.mkdir()
            db = profile / "state.sqlite"
            db.write_bytes(b"previous")
            args = (home, "helper", "private", b"earlier data format")
            run.return_value = CompletedProcess([], 1, b"", args[3])
            check_profiles.check_refusal(*args)
            self.assertNotIn("private", run.call_args.args[0])
            self.assertEqual(run.call_args.kwargs["input"], b"private\n")
            for status, out, err in [(0, b"", args[3]), (1, b"token", args[3]),
                                     (1, b"", b"wrong password"), (-9, b"", args[3])]:
                run.return_value = CompletedProcess([], status, out, err)
                with self.assertRaisesRegex(ValueError, "version refusal"):
                    check_profiles.check_refusal(*args)

            def modify(*_args, **_kwargs):
                db.write_bytes(b"modified")
                return CompletedProcess([], 1, b"", args[3])

            run.side_effect = modify
            with self.assertRaisesRegex(ValueError, "changed a clean database"):
                check_profiles.check_refusal(*args)

    @patch("check_profiles.check_one", return_value="same-device")
    def test_devices_must_be_independent(self, one):
        with self.assertRaisesRegex(ValueError, "independent devices"):
            check_profiles.check("before", "after")
        self.assertEqual(one.call_count, 2)
