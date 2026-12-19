"""Check isolated launch, image verification and failure handling without user data."""

import os
from pathlib import Path
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import zlib

import bundle
import review


REVISION = "a" * 40
APP = Path("/fixture") / bundle.APP


class ReviewTests(unittest.TestCase):
    def setUp(self):
        isolated = patch.dict(os.environ, {"PRIVATE_SETTING": "never pass to the app"}, clear=True)
        isolated.start()
        self.addCleanup(isolated.stop)
        self.failure = None

    def run_command(self, command, *, cwd, env, capture_output, timeout):
        self.assertTrue(capture_output)
        self.assertLessEqual(timeout, 60)
        self.assertEqual(env, dict(HOME=str(cwd), CFFIXED_USER_HOME=str(cwd), TMPDIR=str(cwd),
                                   PATH="/usr/bin:/bin:/usr/sbin:/sbin"))
        self.assertEqual(cwd.stat().st_mode & 0o777, 0o700)
        if command[0] == "/usr/bin/xcrun":
            self.assertEqual(command[1:4], ["swift", "-e", review.CHECK_IMAGES])
            self.assertEqual([p.stem for p in command[4:]], review.SCENES)
            count = b"" if self.failure == "skipped decoder" else str(len(review.SCENES)).encode()
            return subprocess.CompletedProcess(command, int(self.failure == "decode"), stdout=count)
        self.home = cwd
        self.assertEqual(command[0], "/usr/bin/sandbox-exec")
        self.assertEqual(command[-2:], [APP / bundle.CLIENT, "--review"])
        self.assertIn("deny network-outbound", command[-3])
        self.assertIn("deny file-write*", command[-3])
        folder = cwd / ".build/review"
        self.assertFalse(folder.exists())
        if self.failure == "timeout":
            raise subprocess.TimeoutExpired(command, timeout, stderr=b"private diagnostic")
        if self.failure != "skipped":
            folder.mkdir(parents=True)
            for name in [*review.SCENES, "future-view"]:
                (folder / (name + ".png")).write_bytes(name.encode())
            draft = folder / "compact-draft.png"
            if self.failure == "missing":
                draft.unlink()
            elif self.failure == "duplicate":
                draft.write_bytes(b"conversation")
            elif self.failure == "empty":
                draft.write_bytes(b"")
            elif self.failure == "stale":
                os.utime(draft, (1, 1))
            elif self.failure == "linked":
                draft.unlink()
                draft.symlink_to("future-view.png")
        return subprocess.CompletedProcess(command, -5 if self.failure == "trap" else 0,
                                           stderr=b"private diagnostic")

    def test_isolated_launch_and_extra_views(self):
        with patch("subprocess.run", self.run_command):
            review.smoke(APP, REVISION)
        self.assertFalse(self.home.exists())

    def test_no_false_success_or_leaked_diagnostics(self):
        for self.failure in ["trap", "timeout", "skipped", "missing", "empty", "stale", "duplicate",
                             "linked", "skipped decoder", "decode"]:
            with self.subTest(reason=self.failure), patch("subprocess.run", self.run_command), \
                    self.assertRaises(ValueError) as error:
                review.smoke(APP, REVISION)
            self.assertFalse(self.home.exists())
            self.assertNotIn("private diagnostic", str(error.exception))
            self.assertNotIn(str(self.home), str(error.exception))

    def test_ci_rejects_untrusted_context(self):
        dispatch = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                        GITHUB_REPOSITORY="851-labs/lil-code", GITHUB_EVENT_NAME="workflow_dispatch",
                        GITHUB_REF="refs/heads/main", GITHUB_REF_PROTECTED="true", GITHUB_SHA=REVISION,
                        GITHUB_WORKFLOW_SHA=REVISION,
                        GITHUB_WORKFLOW_REF="851-labs/lil-code/.github/workflows/mac-preview.yml@refs/heads/main")
        with patch.dict(os.environ, dispatch), patch("subprocess.run", self.run_command):
            review.smoke(APP, REVISION)
        for key in dispatch:
            with self.subTest(key=key), patch.dict(os.environ, {**dispatch, key: "other"}), \
                    patch("subprocess.run") as run, self.assertRaisesRegex(ValueError, "protected"):
                review.smoke(APP, REVISION)
            run.assert_not_called()


class ImageTests(unittest.TestCase):
    def test_real_decoder_requires_visible_content(self):
        def chunk(tag, payload):
            return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload))

        def frame(row):
            header = struct.pack(">IIBBBBB", 768, 480, 8, 0, 0, 0, 0)
            data = zlib.compress((b"\x00" + row) * 480)
            return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", data) + chunk(b"IEND", b"")

        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "scene.png"
            command = ["/usr/bin/xcrun", "swift", "-e", review.CHECK_IMAGES, path]
            for row, good in [(bytes(range(256)) * 3, True), (bytes(768), False)]:
                path.write_bytes(frame(row))
                result = subprocess.run(command, capture_output=True, timeout=60)
                self.assertEqual(result.returncode == 0, good)
                if good:
                    self.assertEqual(result.stdout.strip(), b"1")


if __name__ == "__main__":
    unittest.main()
