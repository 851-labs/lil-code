"""Verify private receipt without any signing credentials or notarization requests."""

import base64
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import appcast
import bundle
import open_handoff


class HandoffTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.args = SimpleNamespace(
            revision="a" * 40, version="0.1.0", build="7", previous_build="0",
            team_id="TESTTEAM01", public_key=base64.b64encode(bytes(range(32))).decode(),
            feed_url="https://example.org/appcast.xml", download_prefix="https://example.org/dmg/",
            image=self.root / "encrypted.dmg", output=self.root / "private", image_sha256=None)
        self.args.image.write_bytes(b"encrypted fixture")
        self.actual = dict(revision=self.args.revision, version="0.1.0", build=7, previousBuild=0,
                           bundleIdentifier=bundle.BUNDLE_ID, sparkleVersion=bundle.SPARKLE,
                           feedURL=self.args.feed_url, publicEDKey=self.args.public_key)
        self.payload = b"image"
        self.stage = self.root / "actual"
        self.stage.mkdir()
        self.image = self.stage / "Lil-Code-0.1.0-7-arm64.dmg"
        self.image.write_bytes(self.payload)
        self.update = appcast.Update("0.1.0", 7, 0, bundle.sha256(self.image), len(self.payload), "A" * 86 + "==")
        self.manifest = dict(self.actual, diskImage=self.image.name, diskImageSHA256=self.update.sha256,
                             teamID=self.args.team_id, notarizationID="aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
        (self.stage / "candidate.xml").write_bytes(b"candidate")
        (self.stage / "manifest.json").write_text(json.dumps(self.manifest))

    def test_bad_outer_image_or_input_cannot_reach_mount(self):
        with patch("open_handoff._image") as run:
            for key, value in [("image_sha256", "0" * 64), ("revision", "main"),
                               ("feed_url", "http://example.org/feed.xml"), ("previous_build", "7")]:
                with self.subTest(key=key), patch.dict(vars(self.args), {key: value}), self.assertRaises(ValueError):
                    open_handoff.verify(self.args, b"a" * 64)
            with self.assertRaises(ValueError):
                open_handoff.verify(self.args, b"bad password")
            run.assert_not_called()
            run.return_value.stdout = plistlib.dumps({"encrypted": False})
            with self.assertRaisesRegex(ValueError, "encrypted"):
                open_handoff.verify(self.args, b"a" * 64)
            self.assertEqual(run.call_count, 1)
        self.assertFalse(self.args.output.exists())

    def test_cli_refusal_keeps_stdin_and_private_paths_out_of_diagnostics(self):
        cmd = [sys.executable, "-B", open_handoff.__file__]
        for key, value in vars(self.args).items():
            if value is not None:
                cmd.extend(["--" + key.replace("_", "-"), str(value)])
        result = subprocess.run(cmd, input=b"invalid fixture password\n", capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"verification failed", result.stderr)
        self.assertNotIn(b"fixture password", result.stderr)
        self.assertNotIn(str(self.root).encode(), result.stderr)
        self.assertFalse(self.args.output.exists())

    @patch("notary.verify_dmg")
    @patch("appcast.verify_signature")
    @patch("appcast.verify_feed")
    def test_feed_image_app_manifest_and_dispatch_must_agree(self, feed, signature, inspect):
        feed.return_value = self.update
        inspect.return_value = self.actual
        self.assertEqual(open_handoff._verify(self.stage, self.args), self.update)
        feed.assert_called_once_with(b"candidate", self.args)
        signature.assert_called_once_with(self.args.public_key, self.update.signature, self.image)
        inspect.assert_called_once_with(self.image, self.args.team_id)
        for key, value in [("revision", "b" * 40), ("build", "8"), ("team_id", "OTHER00001"),
                           ("version", "0.2.0"), ("previous_build", "5"), ("feed_url", "https://example.org/other")]:
            with self.subTest(key=key), patch.dict(vars(self.args), {key: value}), self.assertRaises(ValueError):
                open_handoff._verify(self.stage, self.args)
        for change in [dict(previousBuild=False), dict(extra="unverified"), dict(notarizationID="not-a-uuid")]:
            (self.stage / "manifest.json").write_text(json.dumps({**self.manifest, **change}))
            with self.assertRaises(ValueError):
                open_handoff._verify(self.stage, self.args)
        self.image.write_bytes(b"wrong")
        inspect.reset_mock()
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            open_handoff._verify(self.stage, self.args)
        inspect.assert_not_called()

    def test_extract_only_after_encryption_check_and_always_detach(self):
        secret = b"0" * 64
        actions = []

        def simulate(*args, password=None):
            actions.append(args[0])
            self.assertNotIn(secret.decode(), str(args))
            if args[0] == "isencrypted":
                return subprocess.CompletedProcess([], 0, stdout=plistlib.dumps({"encrypted": True}))
            if args[0] == "attach":
                self.assertTrue({"-readonly", "-nobrowse", "-noautoopen"} <= set(args))
                volume = args[args.index("-mountpoint") + 1]
                (volume / "unexpected").symlink_to(self.image)
            if args[0] in {"verify", "attach"}:
                self.assertIn("-stdinpass", args)
                self.assertEqual(password, secret)

        with patch("open_handoff._image", side_effect=simulate), patch.object(Path, "is_mount", return_value=True), \
                patch("os.statvfs", return_value=SimpleNamespace(f_flag=os.ST_RDONLY)), self.assertRaisesRegex(
                    ValueError, "Unexpected handoff contents"):
            open_handoff.verify(self.args, secret)
        self.assertEqual(actions, ["isencrypted", "verify", "attach", "detach"])
        self.assertFalse(self.args.output.exists())


if __name__ == "__main__":
    unittest.main()
