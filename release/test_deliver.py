"""No signing material, accounts, GitHub requests or real handoffs."""

import base64
from copy import deepcopy
from datetime import datetime, timedelta, timezone
import hashlib
import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from zipfile import ZipFile, ZipInfo

import bundle
import deliver


SHA = "a" * 40
SOURCE = "b" * 40
IMAGE = b"encrypted disk image fixture"
DMG = "Lil-Code-0.1.0-8-arm64.dmg"
INPUTS = dict(revision=SHA, source_revision=SOURCE, run_id="11", attempt="1", artifact_id="22",
              version="0.1.0", build="8", previous_build="0", archive_sha256="0" * 64,
              image_sha256=hashlib.sha256(IMAGE).hexdigest())


class DeliveryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(dir="/private/tmp")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_dispatch_is_closed_to_untrusted_jobs_and_recipient_inputs(self):
        event = self.root / "event"
        env = dict(GITHUB_EVENT_PATH=event, GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                   GITHUB_REPOSITORY=deliver.REPO, GITHUB_REPOSITORY_ID=str(deliver.REPO_ID),
                   GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REF="refs/heads/main",
                   GITHUB_REF_PROTECTED="true", GITHUB_SHA=SHA, GITHUB_WORKFLOW_SHA=SHA,
                   GITHUB_WORKFLOW_REF=deliver.REPO + "/.github/workflows/mac-delivery.yml@refs/heads/main")
        event.write_text(json.dumps(dict(inputs=INPUTS)))
        self.assertEqual(vars(deliver.dispatch(env)), INPUTS)
        for key in set(env) - {"GITHUB_EVENT_PATH"}:
            with self.subTest(key=key), self.assertRaises(ValueError):
                deliver.dispatch({**env, key: "other"})
        for key in [*INPUTS, "recipient", "public_key"]:
            event.write_text(json.dumps(dict(inputs={**INPUTS, key: "../other"})))
            with self.subTest(key=key), self.assertRaises(ValueError):
                deliver.dispatch(env)

    def test_source_run_and_artifact_must_agree(self):
        success = dict(head_sha=SOURCE, status="completed", conclusion="success", run_attempt=1)
        responses = [
            dict(protected=True, commit=dict(sha=SHA)),
            dict(success, id=11, repository=dict(full_name=deliver.REPO), head_repository=dict(full_name=deliver.REPO),
                 event="workflow_dispatch", head_branch="main", path=deliver.WORKFLOW, name="Mac preview"),
            dict(content=base64.b64encode((bundle.ROOT / deliver.WORKFLOW).read_bytes()).decode()),
            dict(total_count=2, jobs=[dict(success, name="check"), dict(success, name="stage")]),
            dict(id=22, name="encrypted-mac-preview-11-1", digest="sha256:" + INPUTS["archive_sha256"],
                 size_in_bytes=42, expired=False,
                 expires_at=(datetime.now(timezone.utc) + timedelta(hours=1)).isoformat(),
                 workflow_run=dict(id=11, head_branch="main", head_sha=SOURCE,
                                   repository_id=deliver.REPO_ID, head_repository_id=deliver.REPO_ID)),
        ]
        args = SimpleNamespace(**INPUTS)
        with patch("deliver.api", side_effect=responses):
            self.assertEqual(deliver.source(args), 42)
        for path, change in [
            ((0,), dict(protected=False)), ((0, "commit"), dict(sha=SOURCE)),
            ((1,), dict(event="push")), ((1,), dict(run_attempt=2)), ((1,), dict(head_sha=SHA)),
            ((1,), dict(head_branch="feature")), ((1, "head_repository"), dict(full_name="other/fork")),
            ((1,), dict(path="other.yml")), ((2,), dict(content="ZmFrZQ==")),
            ((3, "jobs", 1), dict(conclusion="skipped")), ((3, "jobs", 0), dict(conclusion="failure")),
            ((4,), dict(id=33)), ((4,), dict(digest="other")), ((4,), dict(expired=True)),
            ((4,), dict(expires_at="2000-01-01T00:00:00Z")), ((4,), dict(name="encrypted-mac-preview-11-2")),
            ((4, "workflow_run"), dict(head_repository_id=55)), ((4, "workflow_run"), dict(id=12)),
        ]:
            altered = deepcopy(responses)
            item = altered
            for key in path:
                item = item[key]
            item.update(change)
            with self.subTest(path=path, change=change), patch("deliver.api", side_effect=altered), \
                    self.assertRaises(ValueError):
                deliver.source(args)

    def test_download_pins_both_digests_and_one_regular_file(self):
        for case in ["valid", "wrong archive", "wrong image", "symlink", "path", "extra"]:
            raw = io.BytesIO()
            with ZipFile(raw, "w") as z:
                entry = ZipInfo(("../" if case == "path" else "") + deliver.HANDOFF)
                entry.external_attr = (0o120777 if case == "symlink" else 0o100644) << 16
                z.writestr(entry, IMAGE)
                if case == "extra":
                    z.writestr("extra", IMAGE)
            args = SimpleNamespace(**INPUTS)
            if case != "wrong archive":
                args.archive_sha256 = hashlib.sha256(raw.getvalue()).hexdigest()
            if case == "wrong image":
                args.image_sha256 = "1" * 64
            target = self.root / case
            with self.subTest(case=case), patch("deliver.source", return_value=len(raw.getvalue())), \
                    patch("deliver.api", side_effect=lambda _, f: f.write(raw.getvalue())):
                if case == "valid":
                    deliver.fetch(args, target)
                    self.assertEqual(target.read_bytes(), IMAGE)
                else:
                    with self.assertRaises(ValueError):
                        deliver.fetch(args, target)

    def test_failed_verification_leaves_no_plaintext_or_encrypted_delivery(self):
        env = dict(APPLE_TEAM_ID="fixture", SPARKLE_PUBLIC_ED_KEY="fixture", PREVIEW_FEED_URL="fixture",
                   PREVIEW_DOWNLOAD_PREFIX="fixture")
        def fail(args, password):
            self.assertEqual(password, b"x" * 64)
            self.assertEqual(args.revision, SOURCE)
            self.assertEqual(args.image_sha256, INPUTS["image_sha256"])
            args.output.mkdir()
            (args.output / "partial").write_bytes(b"private")
            raise ValueError("rejected")

        with patch("deliver.recipient"), patch("deliver.encrypt") as encrypt, \
                patch("open_handoff.verify", side_effect=fail), \
                patch.object(sys, "stdin", io.TextIOWrapper(io.BytesIO(b"x" * 64))), \
                self.assertRaisesRegex(ValueError, "rejected"):
            deliver.deliver(SimpleNamespace(**INPUTS), self.root, env)
        encrypt.assert_not_called()
        self.assertEqual(list(self.root.iterdir()), [])

    @unittest.skipUnless(shutil.which("gpg") and shutil.which("gpgconf"), "Optional GnuPG tools unavailable")
    def test_disposable_recipient_round_trip_and_integrity(self):
        home = self.root / "operator"
        home.mkdir(mode=0o700)
        self.addCleanup(subprocess.run, ["gpgconf", "--homedir", home, "--kill", "all"], capture_output=True)
        def gpg(*args, data=b"", check=True):
            return subprocess.run(["gpg", "--homedir", home, "--no-options", "--batch", "--no-tty", *args],
                                  input=data, check=check, capture_output=True)

        flags = ["--pinentry-mode", "loopback", "--passphrase-fd", "0"]
        gpg(*flags, "--quick-generate-key", "Ephemeral Test <test@example.invalid>", "ed25519", "cert", "1d",
            data=b"\n")
        def fingerprints():
            return [s.split(":")[9] for s in gpg("--with-colons", "--list-keys").stdout.decode().splitlines()
                    if s.startswith("fpr:")]
        primary, = fingerprints()
        gpg(*flags, "--quick-add-key", primary, "cv25519", "encrypt", "1d", data=b"\n")
        public = base64.b64encode(gpg("--export", primary).stdout).decode()
        env = dict(PREVIEW_OPERATOR_PUBLIC_KEY_BASE64=public,
                   PREVIEW_OPERATOR_ENCRYPTION_FINGERPRINT=fingerprints()[1])
        for failed, now in [(primary, 0), (fingerprints()[1], 2 * 86400)]:
            with tempfile.TemporaryDirectory(dir=self.root) as tmp, patch("deliver.time.time",
                    return_value=datetime.now(timezone.utc).timestamp() + now), self.assertRaises(ValueError):
                deliver.recipient(Path(tmp), dict(env, PREVIEW_OPERATOR_ENCRYPTION_FINGERPRINT=failed))
        command = deliver.recipient(self.root, env)
        stage = self.root / "stage"
        stage.mkdir()
        original = {DMG: b"download", "manifest.json": b"manifest", "candidate.xml": b"feed"}
        for name, data in original.items():
            (stage / name).write_bytes(data)
        target = self.root / "sealed"
        deliver.encrypt(command, stage, DMG, target)
        sealed = target.read_bytes()
        decrypted = gpg("--status-fd", "2", "--decrypt", data=sealed)
        self.assertIn(b"DECRYPTION_INFO 0 9 2", decrypted.stderr)
        with tarfile.open(fileobj=io.BytesIO(decrypted.stdout)) as archive:
            self.assertEqual(len(archive.getmembers()), 3)
            self.assertEqual({e.name: archive.extractfile(e).read() for e in archive}, original)
        damaged = sealed[:-1] + bytes([sealed[-1] ^ 1])
        self.assertNotEqual(gpg("--decrypt", data=damaged, check=False).returncode, 0)
        (stage / "extra").write_bytes(b"forbidden")
        with self.assertRaises(ValueError):
            deliver.encrypt(command, stage, DMG, self.root / "rejected")


if __name__ == "__main__":
    unittest.main()
