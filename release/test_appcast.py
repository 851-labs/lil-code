"""Offline appcast tests. Set SPARKLE_BIN for real Sparkle/CryptoKit coverage."""

import argparse
import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import appcast
import bundle
import notary
import open_handoff

BIN = os.environ.get("SPARKLE_BIN")
FEED = "https://preview.invalid/appcast.xml"
PREFIX = "https://preview.invalid/downloads/"


class DownloadTests(unittest.TestCase):
    def test_https_only_and_rehearsal_isolation(self):
        for url in ("http://preview.invalid/appcast.xml", "https://preview.invalid/a/../b",
                    FEED + "?token=sample", "https://user@preview.invalid/appcast.xml"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                bundle.validate_url(url, rehearsal=True)
        with self.assertRaises(ValueError):
            bundle.validate_url(FEED)
        with self.assertRaises(ValueError):
            bundle.validate_url("https://updates.example.com/appcast.xml", rehearsal=True)
        with self.assertRaises(ValueError):
            bundle.validate_url(PREFIX[:-1], rehearsal=True, prefix=True)

    @patch("appcast.http.client.HTTPSConnection")
    def test_download_must_be_exact_and_bounded(self, connection):
        response = connection.return_value.getresponse.return_value.__enter__.return_value
        response.getheader.return_value = "identity"
        for response.status in (301, 302, 404, 500):
            with self.assertRaises(ValueError):
                appcast.get(FEED, io.BytesIO(), 50)
        response.status = 200
        with self.assertRaisesRegex(ValueError, "404"):
            appcast.get(FEED, io.BytesIO(), 50, expect_missing=True)
        response.read.side_effect = [b"too long", b""]
        with self.assertRaisesRegex(ValueError, "size"):
            appcast.get(FEED, io.BytesIO(), 5)
        response.status = 404
        appcast.get(FEED, io.BytesIO(), 50, expect_missing=True)
        connection.return_value.close.assert_called()

    def test_only_the_profile_change_has_a_notice(self):
        args = argparse.Namespace(feed_url=FEED, download_prefix=PREFIX)
        for build in (8, 9, 10):
            with self.subTest(build=build):
                item = appcast.Update("0.1.0" if build == 8 else "0.2.0", build,
                                      0 if build == 8 else build - 1, "a" * 64, 128, "A" * 86 + "==")
                raw = item.xml(args)
                if build == 8:
                    self.assertNotIn(b"minimumAutoupdateVersion", raw)
                else:
                    self.assertIn(b"<sparkle:minimumAutoupdateVersion>9</sparkle:minimumAutoupdateVersion>", raw)
                if build != 9:
                    self.assertNotIn(b"<description", raw)
                else:
                    self.assertIn(b'<description sparkle:format="plain-text">', raw)
                    self.assertIn(b"fresh profile", raw)
                    self.assertIn(b"Reconnect your accounts and add your projects again.", raw)

    def test_reject_unsigned_and_bad_trailer(self):
        for raw in (b"<rss/>", b"<rss/><!-- sparkle-signatures:\n-->\n"):
            with self.assertRaisesRegex(ValueError, "signature"):
                appcast.verify_feed(raw, None)


@unittest.skipUnless(BIN, "Set SPARKLE_BIN to Sparkle 2.11.0's bin directory")
class SigningTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.bin = Path(BIN).resolve()
        if bundle.sha256(cls.bin / "sign_update") != appcast.SIGN_UPDATE_SHA256:
            raise RuntimeError("Expected pinned Sparkle 2.11.0 tools")
        cls.seed, cls.key = appcast.test_keys()

    def setUp(self):
        stack = contextlib.ExitStack()
        self.addCleanup(stack.close)
        self.root = Path(stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        self.package = self.root / "package"
        self.package.mkdir()
        self.options = argparse.Namespace(public_key=self.key, feed_url=FEED, download_prefix=PREFIX)
        # The full two-app rehearsal exercises real mounts and bundle verification.
        # These tests isolate the feed boundary with small opaque archive bytes.
        stack.enter_context(patch.object(notary, "mounted", side_effect=lambda _: contextlib.nullcontext(self.root)))
        self.verify = stack.enter_context(patch.object(bundle, "verify", create=True))
        self.get = stack.enter_context(patch.object(appcast, "get", side_effect=AssertionError("unexpected network")))
        self.prepare(1, 0)

    def prepare(self, build, previous):
        self.image = self.package / f"Lil-Code-0.1.0-{build}-arm64.dmg"
        self.image.write_bytes(f"image {build}".encode())
        self.app = dict(revision="1" * 40, version="0.1.0", build=build, previousBuild=previous,
                        bundleIdentifier=bundle.BUNDLE_ID, sparkleVersion=bundle.SPARKLE,
                        feedURL=FEED, publicEDKey=self.key)
        self.verify.return_value = self.app.copy()
        self.write_manifest()

    def write_manifest(self):
        manifest = dict(self.app, diskImage=self.image.name, diskImageSHA256=bundle.sha256(self.image))
        (self.package / "manifest.json").write_text(json.dumps(manifest))

    def invoke(self, action, output, *args, key=None, seed=None, feed=FEED, prefix=PREFIX):
        argv = ["appcast.py", action, "--public-key", key or self.key, "--feed-url", feed,
                "--download-prefix", prefix, "--output", str(output), *map(str, args)]
        source = io.TextIOWrapper(io.BytesIO(((self.seed if seed is None else seed) + "\n").encode()))
        with patch.object(sys, "argv", argv), patch.object(sys, "stdin", source), contextlib.redirect_stdout(io.StringIO()):
            appcast.main()

    def stage(self, directory, previous=None, **kwargs):
        prior = ["--previous", previous] if previous else ["--first"]
        self.invoke("stage", directory, "--package", self.package, "--sparkle-bin", self.bin,
                    "--rehearsal", *prior, **kwargs)
        return directory / "candidate.xml"

    def handoff(self, stage, output):
        self.invoke("handoff", output, "--stage", stage, "--rehearsal-download", self.image, seed="")
        return output / "appcast.xml"

    def test_real_signed_upgrade_and_failed_handoff_preserves_prior(self):
        first = self.stage(self.root / "first")
        published = self.handoff(first.parent, self.root / "prior")
        prior_bytes = published.read_bytes()
        self.prepare(2, 1)
        second = self.stage(self.root / "second", published)
        raw = second.read_bytes()
        update = appcast.verify_feed(raw, self.options)
        self.assertEqual((update.version, update.build, update.previous), ("0.1.0", 2, 1))
        self.assertEqual(update.url(self.options), f"{PREFIX}{bundle.sha256(self.image)}/{self.image.name}")
        self.assertNotIn(self.seed.encode(), raw)
        self.assertEqual(json.loads((second.parent / "manifest.json").read_bytes()),
                         json.loads((self.package / "manifest.json").read_bytes()))
        # Independent interoperability check with the upstream verification mode.
        for args in ([second], [self.image, update.signature]):
            subprocess.run([self.bin / "sign_update", "--ed-key-file", "-", "--verify", *args],
                           input=self.seed + "\n", text=True, check=True, capture_output=True, cwd=self.root)
        original = self.image.read_bytes()
        self.image.write_bytes(original[:-1] + b"!")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.handoff(second.parent, self.root / "damaged")
        self.assertFalse((self.root / "damaged").exists())
        self.assertEqual(published.read_bytes(), prior_bytes)
        self.image.write_bytes(original)
        self.assertEqual(self.handoff(second.parent, self.root / "next").read_bytes(), raw)
        with self.assertRaisesRegex(ValueError, "new output"):
            self.handoff(second.parent, published.parent)
        self.assertEqual(published.read_bytes(), prior_bytes)
        self.get.assert_not_called()

    @patch("notary.verify_dmg")
    def test_signed_release_requires_fresh_live_feed_after_readback(self, verify_dmg):
        feed, prefix = "https://updates.example.com/appcast.xml", "https://assets.example.com/"
        requests = []
        live = {}

        def fetch(url, target, limit, *, expect_missing=False):
            requests.append(url)
            if expect_missing:
                self.assertNotIn(url, live)
            else:
                self.assertLessEqual(len(live[url]), limit)
                target.write(live[url])

        self.get.side_effect = fetch
        for build in (1, 2):
            self.prepare(build, build - 1)
            self.app.update(feedURL=feed)
            verify_dmg.return_value = self.app.copy()
            self.app.update(teamID="TEST123456", notarizationID="10000000-0000-0000-0000-000000000000")
            self.write_manifest()
            staged = self.root / f"release-{build}"
            self.invoke("stage", staged, "--package", self.package, "--sparkle-bin", self.bin,
                        "--team-id", self.app["teamID"], "--first" if build == 1 else "--previous-live",
                        feed=feed, prefix=prefix)
            verify_dmg.assert_called()
            url = f"{prefix}{bundle.sha256(self.image)}/{self.image.name}"
            inputs = argparse.Namespace(
                feed_url=feed, download_prefix=prefix, public_key=self.key, team_id=self.app["teamID"],
                revision=self.app["revision"], version=self.app["version"], build=str(build),
                previous_build=str(build - 1))
            self.assertEqual(open_handoff._verify(staged, inputs).url(inputs), url)
            live[url] = self.image.read_bytes()
            output = self.root / f"handoff-{build}"
            self.invoke("handoff", output, "--stage", staged, seed="", feed=feed, prefix=prefix)
            self.assertEqual(requests[-3:], [feed, url, feed])
            live[feed] = (output / "appcast.xml").read_bytes()
        # A concurrent release got there first. Refuse to authorize this feed again.
        with self.assertRaisesRegex(ValueError, "previous build"):
            self.invoke("handoff", self.root / "stale", "--stage", staged, seed="", feed=feed, prefix=prefix)
        self.assertFalse((self.root / "stale").exists())
        with self.assertRaisesRegex(ValueError, "invalid host"):
            self.invoke("handoff", self.root / "bypass", "--stage", staged,
                        "--rehearsal-download", self.image, seed="", feed=feed, prefix=prefix)

    def test_signed_feed_cannot_silently_drop_the_profile_notice(self):
        # Re-sign with a disposable test key to exercise the strict metadata
        # check independently from signature validation.
        first = appcast.Update("0.2.0", 9, 8, "b" * 64, 19, "A" * 86 + "==")
        raw = first.xml(self.options)
        changed = raw.replace(b"fresh profile", b"shared profile")
        for i, payload in enumerate((raw, changed, raw.replace(b"AutoupdateVersion>9<", b"AutoupdateVersion>8<"))):
            path = self.root / f"offer-{i}.xml"
            path.write_bytes(payload)
            appcast.sign(self.bin / "sign_update", self.seed.encode(), path)
            if i == 0:
                self.assertEqual(appcast.verify_feed(path.read_bytes(), self.options), first)
            else:
                with self.assertRaisesRegex(ValueError, "metadata"):
                    appcast.verify_feed(path.read_bytes(), self.options)

    def test_previous_build_and_bundle_binding(self):
        first = self.stage(self.root / "first")
        original = first.read_bytes()
        for build, previous in ((1, 1), (2, 2), (4, 3)):
            self.prepare(build, previous)
            with self.subTest(build=build), self.assertRaises(ValueError):
                self.stage(self.root / "rejected", first)
        self.prepare(2, 1)
        self.verify.return_value["bundleIdentifier"] = "org.example.other"
        with self.assertRaisesRegex(ValueError, "manifest"):
            self.stage(self.root / "rejected", first)
        self.assertEqual(first.read_bytes(), original)
        self.assertFalse((self.root / "rejected").exists())

    def test_signature_key_and_metadata_failures(self):
        candidate = self.stage(self.root / "good")
        signed = candidate.read_bytes()
        with self.assertRaisesRegex(ValueError, "signature"):
            appcast.verify_feed(signed.replace(b"arm64", b"arm65"), self.options)
        with self.assertRaisesRegex(ValueError, "signature"):
            appcast.verify_feed(signed + b"extra", self.options)
        candidate.write_bytes(signed.replace(bundle.BUNDLE_ID.encode(), b"org.example.other"))
        appcast.sign(self.bin / "sign_update", self.seed.encode(), candidate)
        with self.assertRaisesRegex(ValueError, "bundle identifier"):
            appcast.verify_feed(candidate.read_bytes(), self.options)
        wrong_seed, _ = appcast.test_keys()
        with self.assertRaisesRegex(ValueError, "signature"):
            self.stage(self.root / "wrong", seed=wrong_seed)
        with self.assertRaisesRegex(ValueError, "seed") as error:
            self.stage(self.root / "malformed", seed="secret-marker")
        self.assertNotIn("secret-marker", str(error.exception))
        self.assertFalse((self.root / "wrong").exists())
        self.assertFalse((self.root / "malformed").exists())

    def test_development_manifest_and_damaged_package(self):
        self.app.update(feedURL=None, publicEDKey=None)
        self.write_manifest()
        with self.assertRaisesRegex(ValueError, "feed URL"):
            self.stage(self.root / "dev")
        self.prepare(1, 0)
        self.image.write_bytes(b"corrupt")
        with self.assertRaisesRegex(ValueError, "manifest"):
            self.stage(self.root / "corrupt")
        self.verify.assert_not_called()


if __name__ == "__main__":
    unittest.main()
