"""No Developer ID, keychain or Apple network calls, even on a signing machine."""

import base64
import hashlib
import json
import os
import plistlib
import shlex
import subprocess
import sys
import unittest
from contextlib import nullcontext
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import bundle
import notary


def encoded(data):
    return base64.b64encode(data).decode()


def pem(*certs):
    return "".join(f"-----BEGIN CERTIFICATE-----\n{encoded(cert)}\n-----END CERTIFICATE-----\n"
                   for cert in certs)


TEAM = "TESTTEAM01"
LEAF = b"fixture leaf"
ISSUER = b"fixture issuer"
IDENTITY = hashlib.sha1(LEAF).hexdigest().upper()
ORIGINAL = ["/fixture/a keychain.keychain-db", "/fixture/second.keychain-db"]
REVISION = "01" * 20
FEED = "https://updates.example.org/preview.xml"
KEY = encoded(b"x" * 32)
SUBMISSION = "aaaaaaaa-abcd-1234-5678-000000000000"
PASSWORD = 'test with "quotes" and a \\ slash'
CERT = b"disposable certificate fixture"
API_KEY = b"-----BEGIN PRIVATE KEY-----\nfixture only\n-----END PRIVATE KEY-----"
AUTHORITY = {"assessment:authority:source": "Notarized Developer ID"}
ACCEPTED = {"assessment:verdict": True, "assessment:authority": AUTHORITY}


class SigningTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.package = self.root / "source"
        (self.package / bundle.APP).mkdir(parents=True)
        self.output = self.root / "signed"
        self.env = dict(
            GITHUB_ACTIONS="true", GITHUB_EVENT_NAME="workflow_dispatch",
            GITHUB_REPOSITORY="851-labs/lil-code", GITHUB_REF="refs/heads/main",
            GITHUB_REF_PROTECTED="true", GITHUB_SHA=REVISION, GITHUB_WORKFLOW_SHA=REVISION,
            GITHUB_WORKFLOW_REF="851-labs/lil-code/.github/workflows/mac-preview.yml@refs/heads/main",
            RUNNER_ENVIRONMENT="github-hosted",
            APPLE_CERTIFICATE_BASE64=encoded(CERT), APPLE_CERTIFICATE_PASSWORD=PASSWORD,
            APPLE_API_KEY_BASE64=encoded(API_KEY), APPLE_API_KEY_ID="TESTKEY001",
            APPLE_API_ISSUER_ID="11111111-2222-3333-4444-555555555555",
        )
        self.before = dict(revision=REVISION, version="1.2.3", build=4, previousBuild=3,
                           feedURL=FEED, publicEDKey=KEY, appSHA256="ad hoc")
        self.copied = self.before.copy()
        self.signed = dict(self.before, appSHA256="signed")
        self.mounted = self.signed.copy()
        self.listing = f'  1) {IDENTITY} "Developer ID Application: Fixture ({TEAM})"\n'
        self.actions = []
        self.private = []
        self.failure = None
        self.status = "Accepted"
        self.search_list = ORIGINAL.copy()
        self.imported = pem(LEAF)
        self.chain = pem(LEAF, ISSUER, b"fixture root")
        self.issuer_ou = "G2"
        self.download = ISSUER

    def sign(self, app, identity, keychain):
        self.assertEqual((app.name, identity, keychain), (bundle.APP, IDENTITY, self.private[0]))
        self.assertEqual(self.search_list, [str(keychain), *ORIGINAL])
        self.assertIn("verify-cert", self.actions)
        self.assertIn("set-key-partition-list", self.actions)
        self.assertNotEqual(app, self.package / bundle.APP)
        self.actions.append("bundle.sign")
        if self.failure == "bundle.sign":
            raise subprocess.CalledProcessError(1, ["codesign"])

    def fake_run(self, args, *, check, text, capture_output, input="", env=None):
        self.assertTrue(check and text and capture_output)
        self.assertFalse(set(os.environ).intersection(notary.SECRET_NAMES))
        for value in (PASSWORD, encoded(CERT), encoded(API_KEY)):
            self.assertNotIn(value, str(args))
        action = args[1]
        stdout = stderr = ""
        if action == "--status":
            self.assertEqual(env["LC_ALL"], "C")
            stdout = "assessments enabled\n"
        elif action == "--assess":
            self.assertEqual(args[0], "/usr/sbin/spctl")
            self.assertIn("--raw", args)
            self.assertIn("--ignore-cache", args)
            self.assertIn("--no-cache", args)
            if args[-1].suffix == ".dmg":
                self.assertEqual(args[2:6], ("--type", "open", "--context", "context:primary-signature"))
            else:
                self.assertEqual(args[2:4], ("--type", "execute"))
                self.assertEqual(args[-1].name, bundle.APP)
            stdout = plistlib.dumps(ACCEPTED).decode()
        elif action == "-i":
            self.assertEqual(args[0], "/usr/bin/security")
            words = shlex.split(input)
            action = words[0]
            if action == "create-keychain":
                keychain = Path(words[-1])
                keychain.touch()
                self.private.append(keychain)
            if action == "import":
                self.assertEqual(words[-1], PASSWORD)
                self.assertNotIn("-A", words)
                self.assertIn("-x", words)
                self.assertIn("/usr/bin/codesign", words)
                self.assert_private(Path(words[1]), CERT)
            if action == "set-key-partition-list":
                self.assertEqual(words[1:7], ["-S", "apple-tool:,apple:", "-s", "-t", "private", "-k"])
                self.assertEqual(words[-1], str(self.private[0]))
        elif action == "list-keychains":
            self.assertEqual(args[2:4], ("-d", "user"))
            if len(args) > 4:
                self.assertEqual(args[4], "-s")
                self.search_list = list(args[5:])
            stdout = "".join(f'    "{path}"\n' for path in self.search_list)
        elif action == "set-keychain-settings":
            self.assertEqual(args[2:], ("-lut", "3600", self.private[0]))
        elif action == "find-certificate":
            self.assertEqual(args[2:], ("-a", "-p", self.private[0]))
            stdout = self.imported
        elif action == "x509":
            self.assertEqual(args[0], "/usr/bin/openssl")
            self.assert_private(args[args.index("-in") + 1], LEAF)
            stdout = f"issuer= C=US,O=Apple Inc.,OU={self.issuer_ou},CN=Developer ID Certification Authority\n"
        elif args[0] == "/usr/bin/curl":
            self.assertEqual(args[1], "--disable")
            self.assertIn("=https", args)
            self.assertNotIn("--location", args)
            name = "DeveloperIDG2CA.cer" if self.issuer_ou == "G2" else "DeveloperIDCA.cer"
            self.assertEqual(args[-1], "https://www.apple.com/certificateauthority/" + name)
            args[-2].write_bytes(self.download)
            action = "download"
        elif action == "add-certificates":
            self.assertEqual(args[2:4], ("-k", self.private[0]))
            self.assertEqual(args[-1].read_bytes(), ISSUER)
        elif action == "verify-cert":
            self.assertEqual(self.search_list, [str(self.private[0]), *ORIGINAL])
            self.assertEqual(args[2:-1], ("-q", "-L", "-P", "-p", "codeSign", "-c"))
            self.assertEqual(args[-1].read_bytes(), LEAF)
            stdout = self.chain
        elif action == "find-identity":
            self.assertEqual(args[-1], self.private[0])
            stdout = self.listing
        elif action == "delete-keychain":
            self.assertEqual(args[-1], self.private[0])
        elif action == "create":
            self.assertIn("UDZO", args)
            args[-1].write_bytes(b"image")
        elif action == "--sign":
            self.assertEqual(args[2], IDENTITY)
            self.assertIn("--timestamp", args)
            self.assertEqual(args[args.index("--keychain") + 1], self.private[0])
        elif action == "--display" and self.failure != "timestamp":
            stderr = "Timestamp=fixture"
        elif action == "notarytool":
            self.assertIn("delete-keychain", self.actions)
            self.assertEqual(self.search_list, ORIGINAL)
            self.assertTrue(all(not path.exists() for path in self.private))
            self.assertIn("--wait", args)
            self.assert_private(args[args.index("--key") + 1], API_KEY)
            stdout = json.dumps({"id": SUBMISSION, "status": self.status})
        elif action == "stapler":
            action = args[2]
            if action == "staple":
                args[-1].write_bytes(b"stapled")
        self.actions.append(action)
        if action == self.failure:
            raise subprocess.CalledProcessError(1, args, stderr="private diagnostic")
        return subprocess.CompletedProcess(args, 0, stdout, stderr)

    def assert_private(self, path, contents):
        self.private.append(path)
        self.assertEqual(path.read_bytes(), contents)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertEqual(path.parent.stat().st_mode & 0o777, 0o700)

    def stage(self, **env):
        self.actions.clear()
        self.private.clear()
        pins = {ou: (name, hashlib.sha256(ISSUER).hexdigest())
                for ou, (name, _) in notary.DEVELOPER_ID_CA.items()}
        with patch.dict(os.environ, {**self.env, **env}, clear=True), \
                patch.dict(notary.DEVELOPER_ID_CA, pins), \
                patch.object(bundle, "verify_package", return_value=self.before), \
                patch.object(bundle, "copy_bundle", side_effect=lambda _, app: app.mkdir()), \
                patch.object(bundle, "sign", self.sign), \
                patch.object(bundle, "verify", side_effect=[self.copied, self.signed, self.mounted]), \
                patch.object(notary, "mounted", return_value=nullcontext(self.package)), \
                patch.object(subprocess, "run", self.fake_run):
            notary.stage(self.package, self.output, TEAM, IDENTITY, REVISION, FEED, KEY)

    def test_dispatch_and_secrets_checked_before_running_tools(self):
        for env in [
            {"GITHUB_REF": "refs/heads/feature"}, {"GITHUB_REF_PROTECTED": "false"},
            {"GITHUB_REPOSITORY": "fork/lil-code"}, {"GITHUB_SHA": "f" * 40},
            {"GITHUB_EVENT_NAME": "push"}, {"GITHUB_EVENT_NAME": "pull_request"},
            {"GITHUB_WORKFLOW_REF": "another-workflow"}, {"GITHUB_WORKFLOW_SHA": "f" * 40},
            {"RUNNER_ENVIRONMENT": "self-hosted"},
            {"APPLE_CERTIFICATE_PASSWORD": "line\nbreak"}, {"APPLE_API_KEY_BASE64": "bad!"},
            *[{name: ""} for name in notary.SECRET_NAMES],
        ]:
            with self.subTest(env=env), self.assertRaises(ValueError):
                self.stage(**env)
            self.assertEqual(self.actions, [])

    def test_reject_unreviewed_or_unconfigured_input(self):
        for change in [dict(revision="f" * 40), dict(feedURL=None), dict(publicEDKey=None),
                       dict(feedURL="https://rehearsal.invalid/feed.xml"),
                       dict(publicEDKey=encoded(b"y" * 32))]:
            with self.subTest(change=change), patch.dict(self.before, change), self.assertRaises(ValueError):
                self.stage()
            self.assertEqual(self.actions, [])

    def test_changed_content_at_any_step_stops_handoff(self):
        for manifest, change in [(self.copied, dict(appSHA256="changed")),
                                 (self.signed, dict(build=5)),
                                 (self.mounted, dict(appSHA256="changed"))]:
            with self.subTest(change=change), patch.dict(manifest, change), self.assertRaises(ValueError):
                self.stage()
            self.assertFalse(self.output.exists())
            if manifest is self.copied:
                self.assertNotIn("create-keychain", self.actions)
            elif manifest is self.signed:
                self.assertNotIn("notarytool", self.actions)

    def test_identity_must_be_unique_and_match_team_certificate_and_type(self):
        original = self.listing
        for listing in [original.replace(TEAM, "OTHER00001"), original.replace(IDENTITY, "FF" * 20),
                        original.replace("Application", "Installer"), original * 2, ""]:
            self.listing = listing
            with self.subTest(listing=listing), self.assertRaisesRegex(ValueError, "Developer ID"):
                self.stage()
            self.assertNotIn("bundle.sign", self.actions)
            self.assert_clean()

    def test_gatekeeper_must_be_enabled_before_keychain_access(self):
        with patch("notary.gatekeeper_enabled", return_value=False), self.assertRaisesRegex(
                ValueError, "disabled"):
            self.stage()
        self.assertEqual(self.actions, [])

    def test_keychain_is_hosted_only(self):
        with patch.dict(os.environ, {"RUNNER_ENVIRONMENT": "self-hosted"}), \
                patch("notary._run") as run, self.assertRaisesRegex(ValueError, "GitHub-hosted"):
            with notary._keychain(CERT, PASSWORD, IDENTITY, TEAM):
                self.fail("Unexpected local keychain")
        run.assert_not_called()

    def test_imported_pinned_issuer_needs_no_download_but_still_requires_trust(self):
        self.imported = pem(ISSUER, LEAF)
        self.stage()
        self.assertNotIn("download", self.actions)
        self.assertNotIn("add-certificates", self.actions)
        self.assertIn("verify-cert", self.actions)

    def test_original_apple_issuer(self):
        self.issuer_ou = "Apple Certification Authority"
        self.stage()
        self.assertIn("add-certificates", self.actions)

    def test_chain_must_use_selected_leaf_and_pinned_issuer(self):
        for field, value in [
            ("imported", pem(b"other")), ("imported", pem(LEAF, LEAF)), ("issuer_ou", "Unknown"),
            ("download", b"untrusted"), ("chain", pem(LEAF, ISSUER)),
            ("chain", pem(b"wrong leaf", ISSUER, b"root")), ("chain", pem(LEAF, b"other", b"root")),
        ]:
            with self.subTest(field=field), patch.object(self, field, value), self.assertRaises(ValueError):
                self.stage()
            if field != "chain":
                self.assertNotIn("add-certificates", self.actions)
            self.assertNotIn("bundle.sign", self.actions)
            self.assert_clean()

    @patch("notary.gatekeeper_enabled", return_value=True)
    @patch("notary._run")
    def test_gatekeeper_rejects_overrides_and_incomplete_results_even_with_exit_zero(self, run, enabled):
        cases = [{}, {"assessment:verdict": True},
                 {**ACCEPTED, "assessment:verdict": False},
                 {**ACCEPTED, "assessment:verdict": 1}]
        for authority in [{}, {"assessment:authority:source": " "},
                          {"assessment:authority:override": "security disabled"},
                          {**AUTHORITY, "assessment:authority:override": "other override"},
                          {**AUTHORITY, "assessment:authority:verdict": False},
                          {**AUTHORITY, "assessment:authority:cached": True}]:
            cases.append({**ACCEPTED, "assessment:authority": authority})
        for case in cases:
            run.return_value.stdout = plistlib.dumps(case).decode()
            with self.subTest(case=case), self.assertRaisesRegex(ValueError, "Gatekeeper"):
                notary._assess(self.package, "execute")
        run.return_value.stdout = "accepted"
        with self.assertRaisesRegex(ValueError, "Unreadable"):
            notary._assess(self.package, "execute")
        localized = {"assessment:authority:source": "Développeur vérifié"}
        run.return_value.stdout = plistlib.dumps({**ACCEPTED, "assessment:authority": localized}).decode()
        notary._assess(self.package, "execute")

    def test_gatekeeper_status_is_explicit_and_assessments_recheck_it(self):
        with patch("subprocess.run") as run:
            run.return_value.stdout = "  Assessments  enabled\n"
            self.assertTrue(notary.gatekeeper_enabled())
            run.return_value.stdout = "assessments disabled\n"
            with self.assertRaisesRegex(ValueError, "disabled"):
                notary._assess(self.package, "open")
            run.return_value.stdout = "unknown"
            with self.assertRaisesRegex(ValueError, "status"):
                notary.gatekeeper_enabled()

    def assert_clean(self):
        self.assertIn("delete-keychain", self.actions)
        self.assertEqual(self.search_list, ORIGINAL)
        self.assertTrue(all(not path.parent.exists() for path in self.private))
        self.assertEqual(list(self.root.iterdir()), [self.package])

    def test_failures_clean_up_and_never_expose_output(self):
        errors = (ValueError, subprocess.CalledProcessError)
        for self.failure in ["create-keychain", "set-keychain-settings", "import", "find-certificate",
                             "download", "add-certificates", "verify-cert", "set-key-partition-list",
                             "bundle.sign", "--sign", "timestamp", "delete-keychain", "notarytool",
                             "staple", "validate", "--assess"]:
            with self.subTest(action=self.failure), self.assertRaises(errors):
                self.stage()
            self.assert_clean()
            if self.failure not in ["notarytool", "staple", "validate", "--assess"]:
                self.assertNotIn("notarytool", self.actions)

    def test_rejected_or_pending_is_never_stapled(self):
        for self.status in ["Invalid", "In Progress", None]:
            with self.subTest(status=self.status), self.assertRaisesRegex(ValueError, SUBMISSION):
                self.stage()
            self.assertNotIn("staple", self.actions)
            self.assert_clean()

    def test_artifacts_bound_to_final_stapled_image(self):
        self.stage()
        manifest = json.loads((self.output / "manifest.json").read_text())
        image = self.output / "Lil-Code-1.2.3-4-arm64.dmg"
        self.assertEqual(set(self.output.iterdir()), {image, self.output / "manifest.json"})
        self.assertEqual(image.read_bytes(), b"stapled")
        self.assertEqual(manifest, dict(self.signed, teamID=TEAM, diskImage=image.name,
                                        diskImageSHA256=bundle.sha256(image), notarizationID=SUBMISSION))
        self.assertEqual(self.actions.count("--assess"), 2)
        self.assertTrue(all(not path.parent.exists() for path in self.private))


@unittest.skipUnless(sys.platform == "darwin" and os.getenv("LIL_CODE_TEST_DMG") == "1",
                     "Set LIL_CODE_TEST_DMG=1 on macOS for a real local image")
class ImageTests(unittest.TestCase):
    def test_report_runner_gatekeeper_status(self):
        state = "enabled" if notary.gatekeeper_enabled() else "disabled"
        print(f"Gatekeeper assessments {state} on this runner", flush=True)

    def test_real_ad_hoc_image_and_read_only_mount(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            app = root / "volume" / bundle.APP
            app.mkdir(parents=True)
            (app / "fixture").write_text("local only")
            (app.parent / "Applications").symlink_to("/Applications")
            image = root / "test image.dmg"
            notary.create_dmg(app.parent, image)
            subprocess.run(["/usr/bin/codesign", "-s", "-", "-i", notary.DMG_ID, image], check=True)
            subprocess.run(["/usr/bin/codesign", "--verify", "--strict", image], check=True)
            with self.assertRaises(subprocess.CalledProcessError):
                notary._verify_image_signature(image, TEAM)
            with self.assertRaises(ValueError):
                notary.create_dmg(app.parent, image)
            with self.assertRaisesRegex(RuntimeError, "exercise cleanup"), notary.mounted(image) as volume:
                self.assertTrue(os.statvfs(volume).f_flag & os.ST_RDONLY)
                self.assertEqual((volume / bundle.APP / "fixture").read_text(), "local only")
                self.assertEqual(os.readlink(volume / "Applications"), "/Applications")
                raise RuntimeError("exercise cleanup")
            self.assertFalse(volume.exists())


if __name__ == "__main__":
    unittest.main()
