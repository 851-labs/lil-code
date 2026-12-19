#!/usr/bin/env python3
"""Build a signed preview DMG only on an authorized GitHub Actions dispatch."""

import argparse
import base64
import hashlib
import json
import os
import plistlib
import re
import secrets
import shlex
import signal
import subprocess
import sys
from contextlib import contextmanager
from pathlib import Path
from tempfile import TemporaryDirectory
from uuid import UUID
from xml.parsers.expat import ExpatError

import bundle
from bundle import APP, require

DMG_ID = bundle.BUNDLE_ID + ".dmg"
# DER digests of Apple's public Developer ID intermediates, keyed by issuer OU.
DEVELOPER_ID_CA = {
    "Apple Certification Authority": (
        "DeveloperIDCA.cer", "7afc9d01a62f03a2de9637936d4afe68090d2de18d03f29c88cfb0b1ba63587f"),
    "G2": (
        "DeveloperIDG2CA.cer", "f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a"),
}
SECRET_NAMES = (
    "APPLE_CERTIFICATE_BASE64",
    "APPLE_CERTIFICATE_PASSWORD",
    "APPLE_API_KEY_BASE64",
    "APPLE_API_KEY_ID",
    "APPLE_API_ISSUER_ID",
)


def _run(*args, stdin=""):
    return subprocess.run(args, check=True, text=True, capture_output=True, input=stdin)


def create_dmg(source: Path, image: Path):
    """Write a read-only compressed image from a prepared volume root."""
    if image.suffix != ".dmg" or image.exists() or image.is_symlink():
        raise ValueError("Choose a new .dmg path")
    _run("/usr/bin/hdiutil", "create", "-srcfolder", source, "-volname", "Lil Code",
         "-fs", "HFS+", "-format", "UDZO", "-nospotlight", image)
    _run("/usr/bin/hdiutil", "verify", image)


@contextmanager
def mounted(image: Path):
    """Read a local image without opening Finder or touching /Applications."""
    if image.is_symlink() or not image.is_file():
        raise ValueError("Expected a local disk image")
    with TemporaryDirectory(prefix="lil-code-mount-") as temp:
        root = Path(temp).resolve() / "volume"
        root.mkdir()
        try:
            _run("/usr/bin/hdiutil", "attach", "-readonly", "-nobrowse", "-noautoopen",
                 "-mount", "required", "-mountpoint", root, image.resolve())
            if not root.is_mount():
                raise ValueError("The disk image did not mount at the requested path")
            yield root
        finally:
            if root.is_mount():
                _run("/usr/bin/hdiutil", "detach", root)


def _verify_image_signature(image, team_id):
    if not re.fullmatch(r"[A-Z0-9]{10}", team_id):
        raise ValueError("Invalid Apple team ID")
    requirement = (
        f'identifier "{DMG_ID}" and anchor apple generic and '
        'certificate leaf[field.1.2.840.113635.100.6.1.13] exists and '
        f'certificate leaf[subject.OU] = "{team_id}"'
    )
    _run("/usr/bin/codesign", "--verify", "--strict", "-R=" + requirement, image)
    details = _run("/usr/bin/codesign", "--display", "--verbose=4", image).stderr
    if not re.search(r"^Timestamp=.+", details, re.MULTILINE):
        raise ValueError("The disk image needs a secure signing timestamp")


def gatekeeper_enabled() -> bool:
    """Query the runner without changing its security settings."""
    result = subprocess.run(["/usr/sbin/spctl", "--status"], check=True, text=True,
                            capture_output=True, env={"LC_ALL": "C", "LANG": "C"})
    status = " ".join(result.stdout.lower().split())
    require(status in {"assessments enabled", "assessments disabled"},
            "Unable to determine Gatekeeper assessment status")
    return status == "assessments enabled"


def require_gatekeeper():
    require(gatekeeper_enabled(), "Gatekeeper assessments are disabled on this Mac")


def _assess(path: Path, kind: str):
    require_gatekeeper()
    context = ["--context", "context:primary-signature"] if kind == "open" else []
    result = _run("/usr/sbin/spctl", "--assess", "--type", kind, *context,
                  "--ignore-cache", "--no-cache", "--raw", path)
    try:
        assessment = plistlib.loads(result.stdout.encode())
    except (plistlib.InvalidFileException, ExpatError, ValueError):
        raise ValueError("Unreadable Gatekeeper assessment") from None
    # SecAssessment can replace a rejection with an affirmative verdict and
    # record the override in the authority dictionary. Never accept that result.
    require(isinstance(assessment, dict) and assessment.get("assessment:verdict") is True,
            "Missing positive Gatekeeper verdict")
    authority = assessment.get("assessment:authority")
    require(isinstance(authority, dict)
            and isinstance(authority.get("assessment:authority:source"), str)
            and authority["assessment:authority:source"].strip()
            and "assessment:authority:override" not in authority
            and authority.get("assessment:authority:verdict", True) is True
            and not authority.get("assessment:authority:cached"),
            "Missing, overridden or cached Gatekeeper assessment")


def verify_dmg(image: Path, team_id: str) -> dict:
    """Verify the outer ticket and Gatekeeper policy before inspecting the app."""
    _verify_image_signature(image, team_id)
    _run("/usr/bin/xcrun", "stapler", "validate", image)
    _assess(image, "open")
    _run("/usr/bin/hdiutil", "verify", image)
    with mounted(image) as root:
        app = root / APP
        if app.is_symlink() or not app.is_dir():
            raise ValueError("The disk image must contain the Lil Code app")
        manifest = bundle.verify(app, team_id)
        _assess(app, "execute")
        return manifest


def _security(*args):
    # One command per invocation of security -i. Never expose either password
    # in argv, a shell expansion, a log, or a child process environment.
    words = [str(arg) for arg in args]
    require(all(word.isprintable() for word in words), "Invalid keychain input")
    command = " ".join(json.dumps(word, ensure_ascii=False) for word in words)
    require(len(command.encode()) < 4095, "Keychain input is too long")
    try:
        _run("/usr/bin/security", "-i", stdin=command + "\n")
    except subprocess.CalledProcessError as error:
        raise ValueError(f"Temporary keychain {words[0]} failed with status {error.returncode}") from None


def _private_file(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as file:
        file.write(data)


def _certificates(pem):
    blocks = re.findall(r"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----", pem, re.S)
    return [base64.b64decode("".join(block.split()), validate=True) for block in blocks]


def _verify_chain(keychain, identity):
    imported = _certificates(_run("/usr/bin/security", "find-certificate", "-a", "-p", keychain).stdout)
    selected = [cert for cert in imported if hashlib.sha1(cert).hexdigest().upper() == identity]
    require(len(selected) == 1, "Expected the selected Developer ID leaf certificate")
    leaf = keychain.parent / "leaf.cer"
    _private_file(leaf, selected[0])
    issuer = _run("/usr/bin/openssl", "x509", "-inform", "DER", "-in", leaf,
                  "-issuer", "-nameopt", "RFC2253", "-noout").stdout.strip()
    match = re.fullmatch(r"issuer=\s*C=US,O=Apple Inc\.,OU=([^,]+),CN=Developer ID Certification Authority",
                         issuer)
    require(match and match[1] in DEVELOPER_ID_CA, "Unrecognized Apple Developer ID issuer")
    name, expected = DEVELOPER_ID_CA[match[1]]
    if not any(hashlib.sha256(cert).hexdigest() == expected for cert in imported):
        issuer_path = keychain.parent / name
        try:
            _run("/usr/bin/curl", "--disable", "--fail", "--silent", "--proto", "=https",
                 "--retry", "2", "--max-time", "30", "--max-filesize", "16384",
                 "--output", issuer_path, "https://www.apple.com/certificateauthority/" + name)
        except subprocess.CalledProcessError:
            raise ValueError("Unable to fetch the Apple Developer ID intermediate") from None
        require(bundle.sha256(issuer_path) == expected, "Apple Developer ID intermediate digest mismatch")
        # Import an intermediate, never a new trust anchor.
        _run("/usr/bin/security", "add-certificates", "-k", keychain, issuer_path)
    # Like codesign, use the normal search list for the issuer. Require local
    # resolution to an existing trusted root through the pinned intermediate.
    try:
        verified = _run("/usr/bin/security", "verify-cert", "-q", "-L", "-P",
                        "-p", "codeSign", "-c", leaf)
    except subprocess.CalledProcessError:
        raise ValueError("Apple Developer ID chain failed local code signing trust evaluation") from None
    chain = _certificates(verified.stdout)
    require(len(chain) >= 3 and chain[0] == selected[0] and hashlib.sha256(chain[1]).hexdigest() == expected,
            "Unexpected Apple Developer ID certificate chain")


def _search_list():
    return shlex.split(_run("/usr/bin/security", "list-keychains", "-d", "user").stdout)


def _set_search_list(entries):
    _run("/usr/bin/security", "list-keychains", "-d", "user", "-s", *entries)
    require([Path(path).resolve() for path in _search_list()] == [Path(path).resolve() for path in entries],
            "Unable to verify the signing runner's keychain search list")


@contextmanager
def _keychain(certificate, password, identity, team_id):
    require(os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "Temporary signing keychains require a GitHub-hosted runner")
    original = _search_list()
    with TemporaryDirectory(prefix="lil-code-identity-") as temp:
        keychain = Path(temp).resolve() / "signing.keychain-db"
        p12 = Path(temp) / "identity.p12"
        unlock = secrets.token_hex(32)
        try:
            _security("create-keychain", "-p", unlock, keychain)
            # --keychain limits codesign identity lookup, not chain discovery.
            _set_search_list([str(keychain), *original])
            _run("/usr/bin/security", "set-keychain-settings", "-lut", "3600", keychain)
            _security("unlock-keychain", "-p", unlock, keychain)
            _private_file(p12, certificate)
            _security("import", p12, "-k", keychain, "-f", "pkcs12", "-x",
                      "-T", "/usr/bin/codesign", "-P", password)
            p12.unlink()
            _verify_chain(keychain, identity)
            listing = _run("/usr/bin/security", "find-identity", "-v", "-p",
                           "codesigning", keychain).stdout
            identities = re.findall(r'^\s*\d+\)\s+([A-Fa-f0-9]{40})\s+"([^"\n]+)"', listing, re.M)
            require(len(identities) == 1 and identities[0][0].upper() == identity
                    and re.fullmatch(rf"Developer ID Application: .+ \({team_id}\)", identities[0][1]),
                    "Expected the selected Developer ID Application identity and team")
            _security("set-key-partition-list", "-S", "apple-tool:,apple:", "-s", "-t", "private",
                      "-k", unlock, keychain)
            _security("unlock-keychain", "-p", unlock, keychain)
            yield keychain
        finally:
            try:
                if keychain.exists():
                    _run("/usr/bin/security", "delete-keychain", keychain)
            finally:
                _set_search_list(original)


def _credentials():
    # Remove secrets before any process, including package verification, can inherit them.
    values = [os.environ.pop(name, "") for name in SECRET_NAMES]
    for name, value in zip(SECRET_NAMES, values):
        require(value, f"Missing {name}")
    cert, password, key, key_id, issuer = values
    require(password.isprintable(), "Use a single printable certificate password")
    require(re.fullmatch(r"[A-Z0-9]{10,64}", key_id), "Invalid App Store Connect key ID")
    require(str(UUID(issuer)) == issuer.lower(), "Invalid App Store Connect issuer ID")
    private_key = base64.b64decode(key, validate=True)
    require(private_key.startswith(b"-----BEGIN PRIVATE KEY-----")
            and private_key.rstrip().endswith(b"-----END PRIVATE KEY-----"),
            "Expected a base64 App Store Connect team API key")
    return base64.b64decode(cert, validate=True), password, private_key, key_id, issuer


def _notarize(image, key, key_id, issuer):
    with TemporaryDirectory(prefix="lil-code-notary-") as temp:
        key_path = Path(temp) / "AuthKey.p8"
        _private_file(key_path, key)
        result = _run("/usr/bin/xcrun", "notarytool", "submit", image, "--key", key_path,
                      "--key-id", key_id, "--issuer", issuer, "--wait", "--timeout", "30m",
                      "--output-format", "json")
    reply = json.loads(result.stdout)
    require(isinstance(reply, dict) and isinstance(reply.get("id"), str),
            "Missing Apple notarization submission ID")
    submission = str(UUID(reply["id"]))
    require(reply.get("status") == "Accepted",
            f"Apple did not accept submission {submission}. Check the notarization log.")
    _run("/usr/bin/xcrun", "stapler", "staple", image)
    return submission


def _authorize(revision, team_id, identity):
    expected = {
        "GITHUB_ACTIONS": "true",
        "GITHUB_EVENT_NAME": "workflow_dispatch",
        "GITHUB_REPOSITORY": "851-labs/lil-code",
        "GITHUB_REF": "refs/heads/main",
        "GITHUB_REF_PROTECTED": "true",
        "GITHUB_SHA": revision,
        "GITHUB_WORKFLOW_REF": "851-labs/lil-code/.github/workflows/mac-preview.yml@refs/heads/main",
        "GITHUB_WORKFLOW_SHA": revision,
        "RUNNER_ENVIRONMENT": "github-hosted",
    }
    require(re.fullmatch(r"[0-9a-f]{40}", revision)
            and all(os.environ.get(k) == v for k, v in expected.items()),
            "Signing requires a reviewed manual dispatch on protected main")
    require(re.fullmatch(r"[A-Z0-9]{10}", team_id), "Invalid Apple team ID")
    require(re.fullmatch(r"[A-F0-9]{40}", identity), "Use the full certificate SHA-1 fingerprint")


def stage(package: Path, output: Path, team_id: str, identity: str, revision: str,
          feed_url: str, public_ed_key: str):
    """Sign a verified copy. Expose only the fully assessed image and its manifest."""
    identity = identity.upper()
    _authorize(revision, team_id, identity)
    certificate, password, key, key_id, issuer = _credentials()
    output = bundle.check_output(output)
    require(package.resolve() not in output.parents, "Keep signed output separate from input")
    before = bundle.verify_package(package)
    require(before["revision"] == revision, "Package does not match the reviewed commit")
    bundle.validate_url(feed_url)
    bundle.validate_key(public_ed_key)
    require(before["feedURL"] == feed_url and before["publicEDKey"] == public_ed_key,
            "Package does not match the preview feed and public key")
    require_gatekeeper()

    with TemporaryDirectory(prefix=".lil-code-sign-", dir=output.parent) as temp:
        volume = Path(temp) / "volume"
        volume.mkdir()
        app = volume / APP
        bundle.copy_bundle(package / APP, app)
        require(bundle.verify(app) == before, "Copied app differs from the verified package")
        (volume / "Applications").symlink_to("/Applications")
        product = Path(temp) / "product"
        product.mkdir()
        image = product / f'Lil-Code-{before["version"]}-{before["build"]}-arm64.dmg'
        with _keychain(certificate, password, identity, team_id) as keychain:
            bundle.sign(app, identity, keychain)
            signed = bundle.verify(app, team_id)
            require(all(signed[k] == value for k, value in before.items()
                        if k not in {"appSHA256", "helperSHA256"}),
                    "Signing changed the package metadata")
            create_dmg(volume, image)
            try:
                _run("/usr/bin/codesign", "--sign", identity, "--keychain", keychain,
                     "--timestamp", "--identifier", DMG_ID, image)
            except subprocess.CalledProcessError as error:
                raise bundle.signing_error(image, error) from None
            _verify_image_signature(image, team_id)

        submission = _notarize(image, key, key_id, issuer)
        require(verify_dmg(image, team_id) == signed, "Mounted app differs from the signed app")
        manifest = dict(signed, diskImage=image.name, diskImageSHA256=bundle.sha256(image),
                        teamID=team_id, notarizationID=submission)
        (product / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        product.rename(bundle.check_output(output))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--package", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--team-id", required=True)
    parser.add_argument("--identity", required=True, help="Developer ID Application fingerprint")
    parser.add_argument("--revision", required=True, help="reviewed main commit")
    parser.add_argument("--feed-url", required=True)
    parser.add_argument("--public-ed-key", required=True)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Signing interrupted"))
    try:
        stage(**vars(args))
    except subprocess.CalledProcessError as error:
        # The command, stderr and stdout may include credential details.
        tool = Path(error.cmd[0]).name
        sys.exit(f"{tool} failed with status {error.returncode}. No image staged.")
    except (ValueError, OSError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
