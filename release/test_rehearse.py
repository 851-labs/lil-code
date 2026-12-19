"""Offline rehearsal tests. Set SPARKLE_BIN for the disposable signature check."""

import argparse
import json
import os
from pathlib import Path
import shutil
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import Mock, patch

import appcast
import bundle
import rehearse


class RehearsalTests(unittest.TestCase):
    def test_only_a_fresh_chain_of_unconfigured_packages(self):
        first = dict(build=10, previousBuild=0, feedURL=None, publicEDKey=None)
        second = dict(first, build=11, previousBuild=10)
        rehearse.validate_pair(first, second)
        for bad_a, bad_b in [
            (dict(first, feedURL=rehearse.FEED), second),
            (first, dict(second, publicEDKey="unexpected")),
            (dict(first, previousBuild=9), second),
            (first, dict(second, previousBuild=9)),
            (first, dict(second, build=10)),
            (second, first),
        ]:
            with self.subTest(first=bad_a, second=bad_b), self.assertRaises(ValueError):
                rehearse.validate_pair(bad_a, bad_b)

    @unittest.skipUnless(os.getenv("SPARKLE_BIN"), "Set SPARKLE_BIN to exercise the official verifier")
    def test_sparkle_recognizes_one_changed_byte(self):
        tools = Path(os.environ["SPARKLE_BIN"]).resolve()
        seed, key = appcast.test_keys()
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            signer = root / "signer"
            shutil.copyfile(tools / "sign_update", signer)
            self.assertEqual(bundle.sha256(signer), appcast.SIGN_UPDATE_SHA256)
            signer.chmod(0o700)
            candidate = root / "Lil-Code-0.1.0-2-arm64.dmg"
            candidate.write_bytes(b"fixture A")
            damaged = root / "damaged.dmg"
            damaged.write_bytes(b"fixture B")
            signature = appcast.sign(signer, seed.encode(), candidate)
            update = appcast.Update("0.1.0", 2, 1, bundle.sha256(candidate), candidate.stat().st_size, signature)
            options = argparse.Namespace(feed_url=rehearse.FEED, download_prefix=rehearse.DOWNLOADS)
            feed = root / "candidate.xml"
            feed.write_bytes(update.xml(options))
            appcast.sign(signer, seed.encode(), feed)
            rehearse.check_sparkle(root, tools, seed, key, candidate, damaged)

    def test_occupied_profile_is_never_managed(self):
        service = rehearse.Service(None, None)
        service.run = Mock(return_value={"state": "ready"})
        with self.assertRaisesRegex(ValueError, "occupied"), service.running("unused"):
            self.fail("Unexpected launch")
        service.run.assert_called_once_with("discover")

    @patch("rehearse.subprocess.run")
    def test_private_input_is_only_on_stdin(self, run):
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            service = rehearse.Service(home / "helper", home)
            key = service.control["controlKey"]
            run.return_value = CompletedProcess([], 1, stderr=key.encode())
            with self.assertRaises(ValueError) as error:
                service.run("ensure", private=service.control)
            command, options = run.call_args
            self.assertEqual(json.loads(options["input"]), service.control)
            self.assertNotIn(key, repr((command, options["env"], str(error.exception))))
            self.assertEqual(options["env"]["HOME"], str(home))
            self.assertEqual(command[0][-2:], ["--profile", home / "profile"])
            self.assertTrue(options["capture_output"])

    def test_lost_launch_reply_reconnects_without_permission_to_restart(self):
        service = rehearse.Service(None, None)
        discovered = {"state": "ready", "instanceId": "mine"}
        service.run = Mock(side_effect=[
            {"state": "vacant"}, ValueError("lost reply"), discovered,
            dict(discovered, started=False), {"state": "stopped"}, {"state": "vacant"},
        ])
        with self.assertRaisesRegex(ValueError, "lost reply"), service.running("temporary"):
            self.fail("Startup response was lost")
        calls = service.run.call_args_list
        self.assertEqual(calls[3].kwargs["private"], service.control)
        self.assertNotIn("passphrase", calls[3].kwargs["private"])
        self.assertEqual(calls[4].args, ("stop", "--instance", "mine"))

    def test_cleanup_cannot_target_a_replacement(self):
        service = rehearse.Service(None, None)
        service.run = Mock(side_effect=[
            {"state": "vacant"},
            {"instanceId": "old", "url": "http://127.0.0.1:12345", "started": True},
            {"instanceId": "replacement"},
            {"instanceId": "replacement"},
        ])
        with self.assertRaisesRegex(ValueError, "identity"), service.running("unused"):
            self.fail("Must reject the changed identity")
        self.assertEqual([call.args[0] for call in service.run.call_args_list],
                         ["discover", "ensure", "discover", "discover"])

    def test_upgrade_requires_old_device_and_new_process(self):
        previous = dict(instanceId="a", deviceId="one")
        for instance, device in [("a", "one"), ("b", "other")]:
            service = Mock(instance=instance, ready=dict(deviceId=device))
            with self.assertRaisesRegex(ValueError, "fresh instance"):
                rehearse.restore(service, previous, None, [])
            service.run.assert_not_called()

    @patch("rehearse.history", side_effect=[{"turns": 1}, {"turns": 2}])
    def test_a_retry_with_the_same_receipt_must_not_duplicate_the_turn(self, history):
        service = Mock(instance="b", ready={"deviceId": "one"})
        service.call.return_value = {"turnId": "turn"}
        requests = [("thread.start", {"requestId": "original"}, {"turnId": "turn"})]
        with self.assertRaisesRegex(ValueError, "Retry changed"):
            rehearse.restore(service, dict(instanceId="a", deviceId="one"), {"turns": 1}, requests)
        service.call.assert_called_once_with("thread.start", requestId="original")


if __name__ == "__main__":
    unittest.main()
