import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import unittest

import bundle
import open_handoff
import seal


class TransferTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.stage = self.root / "candidate"
        self.stage.mkdir()
        image = self.stage / "Lil-Code-0.1.0-1-arm64.dmg"
        image.write_bytes(b"stand-in for the final notarized download")
        self.manifest = {"diskImage": image.name, "diskImageSHA256": bundle.sha256(image)}
        (self.stage / "manifest.json").write_text(json.dumps(self.manifest))
        (self.stage / "candidate.xml").write_text("<rss/>")
        self.output = self.root / "handoff.dmg"
        self.password = secrets.token_hex(32).encode()

    def test_missing_password_and_unexpected_files_block_upload(self):
        with self.assertRaises(ValueError):
            seal.seal(self.stage, self.output, b"")
        (self.stage / "unexpected.log").write_text("fixture")
        with self.assertRaises(ValueError):
            seal.seal(self.stage, self.output, self.password)
        self.assertFalse(self.output.exists())

    @unittest.skipUnless(os.getenv("LIL_CODE_TEST_DMG") == "1", "Set LIL_CODE_TEST_DMG=1 on macOS")
    def test_real_handoff_requires_the_supplied_password(self):
        seal.seal(self.stage, self.output, self.password)
        verify = ["/usr/bin/hdiutil", "verify", "-stdinpass", self.output]
        subprocess.run(verify, input=self.password, capture_output=True, check=True)
        rejected = subprocess.run(verify, input=secrets.token_hex(32).encode(), capture_output=True)
        self.assertNotEqual(rejected.returncode, 0)
        private = self.root / "private"
        private.mkdir(mode=0o700)
        open_handoff._extract(self.output, private, self.manifest["diskImage"], self.password)
        self.assertEqual({p.name: p.read_bytes() for p in private.iterdir()},
                         {p.name: p.read_bytes() for p in self.stage.iterdir()})
        self.assertFalse((self.root / "volume").is_mount())


if __name__ == "__main__":
    unittest.main()
