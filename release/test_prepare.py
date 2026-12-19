import base64
import os
from pathlib import Path
import unittest
from unittest.mock import patch

import prepare


class DispatchTests(unittest.TestCase):
    def setUp(self):
        self.approved = dict(revision="a" * 40, version="0.1.0", build=2, previousBuild=1,
                             feedURL="https://updates.example.com/preview.xml",
                             publicEDKey=base64.b64encode(bytes(range(32))).decode())
        settings = dict(
            GITHUB_SHA=self.approved["revision"], REVIEWED_REVISION=self.approved["revision"],
            PREVIEW_VERSION=self.approved["version"], PREVIEW_BUILD="2", PREVIOUS_BUILD="1",
            PREVIEW_FEED_URL=self.approved["feedURL"], SPARKLE_PUBLIC_ED_KEY=self.approved["publicEDKey"],
            PREVIEW_DOWNLOAD_PREFIX="https://assets.example.com/",
        )
        env = patch.dict(os.environ, settings, clear=True)
        env.start()
        self.addCleanup(env.stop)
        enabled = patch("notary.gatekeeper_enabled", return_value=True)
        self.gatekeeper = enabled.start()
        self.addCleanup(enabled.stop)
        self.output = Path("fixture")

    @patch("package.package")
    @patch("appcast.check_previous", side_effect=ValueError("stale"))
    def test_no_build_on_unreviewed_revision_or_stale_feed(self, check, build):
        for key, value in (("GITHUB_SHA", "b" * 40), ("PREVIEW_BUILD", "1"), ("SPARKLE_PUBLIC_ED_KEY", ""),
                           ("PREVIEW_DOWNLOAD_PREFIX", "http://assets.example.com/"),
                           ("PREVIEW_FEED_URL", "https://updates.invalid/feed")):
            with patch.dict(os.environ, {key: value}), self.assertRaises(ValueError):
                prepare.prepare(self.output)
        check.assert_not_called()
        self.gatekeeper.return_value = False
        with self.assertRaisesRegex(ValueError, "disabled"):
            prepare.prepare(self.output)
        check.assert_not_called()
        self.gatekeeper.return_value = True
        with self.assertRaisesRegex(ValueError, "stale"):
            prepare.prepare(self.output)
        build.assert_not_called()

    @patch("bundle.verify_package")
    @patch("package.package")
    @patch("appcast.check_previous")
    def test_verified_package_must_match_all_dispatch_inputs(self, check, build, verify):
        verify.return_value = self.approved
        prepare.prepare(self.output)
        self.assertEqual(check.call_args.args[1], 1)
        build.assert_called_once_with("a" * 40, "0.1.0", "2", "1", self.output,
                                      self.approved["feedURL"], self.approved["publicEDKey"])
        for key in self.approved:
            verify.return_value = {**self.approved, key: None}
            with self.assertRaisesRegex(ValueError, "approved"):
                prepare.prepare(self.output)


if __name__ == "__main__":
    unittest.main()
