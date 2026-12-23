#!/usr/bin/env python3
"""Stage a single signed Lil Code update, then verify its download before handoff."""

import argparse
import base64
import http.client
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urlsplit
from uuid import UUID

import bundle
import notary

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
PREVIEW = "urn:com.dylanplayer.lil-code:preview"
# bin/sign_update from the checksum-verified Sparkle 2.11.0 SwiftPM archive.
SIGN_UPDATE_SHA256 = "43c249771bafc3aa581228abae00731a012d324691b8292860896635050be76b"
MAX_FEED = 64 * 1024
MAX_IMAGE = 2 * 1024**3

# A single-item feed can take someone straight from 0.1.0 to any later
# preview. Keep that upgrade interactive even when users skip a release.
NEW_PROFILE_BUILD = 9


def test_keys():
    """Return an ephemeral Sparkle seed and public key without using the keychain."""
    script = """
        import CryptoKit
        import Foundation
        let key = Curve25519.Signing.PrivateKey()
        print(key.rawRepresentation.base64EncodedString(), key.publicKey.rawRepresentation.base64EncodedString())
    """
    return tuple(subprocess.check_output(["/usr/bin/xcrun", "swift", "-e", script], text=True).split())


def verify_signature(public_key, signature, payload):
    # Sparkle's sign_update --verify needs a *private* key. Handoff has only
    # the public key pinned in the client. Use CryptoKit for both checks.
    script = """
        import CryptoKit
        import Foundation
        let args = CommandLine.arguments
        guard let rawKey = Data(base64Encoded: args[1]),
              let key = try? Curve25519.Signing.PublicKey(rawRepresentation: rawKey),
              let signature = Data(base64Encoded: args[2]) else { exit(1) }
        let message = args.count == 4
            ? try Data(contentsOf: URL(fileURLWithPath: args[3]), options: .mappedIfSafe)
            : FileHandle.standardInput.readDataToEndOfFile()
        exit(key.isValidSignature(signature, for: message) ? 0 : 1)
    """
    cmd = ["/usr/bin/xcrun", "swift", "-e", script, public_key, signature]
    if isinstance(payload, Path):
        cmd.append(str(payload))
        payload = b""
    if subprocess.run(cmd, input=payload).returncode:
        raise ValueError("Ed25519 signature does not match the configured Sparkle public key")


def sign(tool, seed, path):
    # sign_update uses the keychain by default and can echo malformed input.
    # Run in a private directory, so '-' can only mean standard input.
    result = subprocess.run(
        [tool, "--ed-key-file", "-", "--disable-signing-warning", "-p", path],
        cwd=tool.parent, input=seed + b"\n", capture_output=True,
        env={"PATH": "/usr/bin:/bin"},
    )
    if result.returncode:
        raise ValueError("Sparkle sign_update failed")
    return result.stdout.strip().decode("ascii")


@dataclass(frozen=True)
class Update:
    version: str
    build: int
    previous: int
    sha256: str
    size: int
    signature: str

    def __post_init__(self):
        if not isinstance(self.version, str) or not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", self.version):
            raise ValueError("Expected a numeric marketing version")
        if type(self.build) is not int or type(self.previous) is not int or not self.build > self.previous >= 0:
            raise ValueError("The new build must increase")
        if not re.fullmatch("[0-9a-f]{64}", self.sha256) or not 0 < self.size <= MAX_IMAGE:
            raise ValueError("Invalid disk image digest or size")
        if not re.fullmatch("[A-Za-z0-9+/]{86}==", self.signature):
            raise ValueError("Invalid disk image signature")

    @property
    def filename(self):
        return f"Lil-Code-{self.version}-{self.build}-arm64.dmg"

    def url(self, args):
        return f"{args.download_prefix}{self.sha256}/{self.filename}"

    def verify_image(self, path, key):
        if path.stat().st_size != self.size or bundle.sha256(path) != self.sha256:
            raise ValueError("Downloaded disk image size or SHA-256 does not match the signed feed")
        verify_signature(key, self.signature, path)

    def xml(self, args):
        # The URL validators restrict paths to unreserved ASCII. The previous
        # build is signed too, so an old candidate cannot replace a newer feed.
        notice = ""
        if self.build >= NEW_PROFILE_BUILD:
            notice = f"""      <sparkle:minimumAutoupdateVersion>{NEW_PROFILE_BUILD}</sparkle:minimumAutoupdateVersion>
      <description sparkle:format="plain-text">Upgrading from 0.1.0? This update starts a fresh profile. Reconnect your accounts and add your projects again.

Your previous conversations and drafts stay on this Mac. To reopen them, quit Lil Code and reinstall 0.1.0 from code.lil.tech/mac-preview.</description>
"""
        return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:sparkle="{SPARKLE}" xmlns:lil="{PREVIEW}">
  <channel>
    <title>Lil Code Preview</title>
    <link>{args.feed_url}</link>
    <sparkle:bundleIdentifier>{bundle.BUNDLE_ID}</sparkle:bundleIdentifier>
    <item>
      <title>Lil Code {self.version} ({self.build})</title>
      <sparkle:version>{self.build}</sparkle:version>
      <sparkle:shortVersionString>{self.version}</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>{bundle.MINIMUM}</sparkle:minimumSystemVersion>
      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
{notice}      <lil:previousBuild>{self.previous}</lil:previousBuild>
      <enclosure url="{self.url(args)}" length="{self.size}" type="application/octet-stream"
                 sparkle:edSignature="{self.signature}" />
    </item>
  </channel>
</rss>
""".encode()


def verify_feed(data, args):
    # Match Sparkle 2.11's SPUExtractAppcastContent. Reject trailing bytes,
    # malformed lengths and ambiguous metadata before using any download URL.
    content, _, trailer = data.rpartition(b"<!-- sparkle-signatures:\n")
    match = re.fullmatch(rb"edSignature: ([A-Za-z0-9+/]{86}==)\nlength: ([0-9]+)\n-->\n", trailer)
    if len(data) > MAX_FEED or not match or match[2] != str(len(content)).encode():
        raise ValueError("Missing or malformed Sparkle feed signature")
    verify_signature(args.public_key, match[1].decode("ascii"), content)
    channel = ET.fromstring(content).find("channel")
    ns = {"sparkle": SPARKLE, "lil": PREVIEW}
    if channel is None or channel.findtext("sparkle:bundleIdentifier", namespaces=ns) != bundle.BUNDLE_ID:
        raise ValueError("Unexpected feed bundle identifier")
    item = channel.find("item")
    enclosure = channel.find("item/enclosure")
    if item is None or enclosure is None:
        raise ValueError("Missing update enclosure")
    update = Update(
        item.findtext("sparkle:shortVersionString", "", ns),
        int(item.findtext("sparkle:version", "", ns)),
        int(item.findtext("lil:previousBuild", "", ns)),
        enclosure.get("url", "").rpartition("/")[0].rpartition("/")[2],
        int(enclosure.get("length", "")),
        enclosure.get(f"{{{SPARKLE}}}edSignature", ""),
    )
    if update.xml(args) != content:
        raise ValueError("Unexpected preview feed metadata or download URL")
    return update


def get(url, target, limit, *, expect_missing=False):
    # Only accept the exact configured HTTPS object. No redirects, credentials,
    # transparent decompression or implicit use of a local file.
    parsed = urlsplit(url)
    connection = http.client.HTTPSConnection(parsed.hostname, timeout=60)
    try:
        connection.request("GET", parsed.path, headers={"Cache-Control": "no-cache"})
        with connection.getresponse() as response:
            if expect_missing:
                if response.status != 404:
                    raise ValueError("First release requires a confirmed HTTP 404 for the feed")
                return
            if response.status != 200 or response.getheader("Content-Encoding", "identity") != "identity":
                raise ValueError(f"Expected an unmodified HTTPS download, got HTTP {response.status}")
            while True:
                block = response.read(min(limit + 1, 1024 * 1024))
                if not block:
                    return
                limit -= len(block)
                if limit < 0:
                    raise ValueError("Download exceeds the expected size")
                target.write(block)
    finally:
        connection.close()


def check_previous(args, previous):
    source = io.BytesIO()
    if getattr(args, "previous", None):
        with args.previous.open("rb") as stream:
            source.write(stream.read(MAX_FEED + 1))
    else:
        get(args.feed_url, source, MAX_FEED, expect_missing=previous == 0)
        if previous == 0:
            return
    if verify_feed(source.getvalue(), args).build != previous:
        raise ValueError("Previous signed feed does not match the expected previous build")


def stage(args, scratch, output):
    path = args.package / "manifest.json"
    if (args.package.is_symlink() or path.is_symlink() or not path.is_file()
            or path.stat().st_size > 16384):
        raise ValueError("Missing or unsafe disk image manifest")
    manifest = json.loads(path.read_bytes())
    if (manifest["bundleIdentifier"] != bundle.BUNDLE_ID or manifest["feedURL"] != args.feed_url
            or manifest["publicEDKey"] != args.public_key or manifest["sparkleVersion"] != bundle.SPARKLE):
        raise ValueError("Package has the wrong app identifier, feed URL, public key or Sparkle version")
    build, previous = manifest["build"], manifest["previousBuild"]
    bundle.validate_version(manifest["revision"], manifest["version"], str(build), str(previous))
    if args.first != (previous == 0):
        raise ValueError("--first is required and only allowed for previous build 0")
    if (args.rehearsal and args.previous_live) or (not args.rehearsal and args.previous):
        raise ValueError("Use a local prior feed for rehearsals and the live feed for release builds")
    # Consume the pipe before invoking any image inspection commands.
    if sys.stdin.isatty():
        raise ValueError("Supply a Sparkle seed on standard input from the signing environment")
    seed = sys.stdin.buffer.read(47).removesuffix(b"\n").removesuffix(b"\r")
    if not re.fullmatch(rb"[A-Za-z0-9+/]{43}=", seed) or base64.b64encode(base64.b64decode(seed)) != seed:
        raise ValueError("Expected the canonical base64-encoded 32-byte Sparkle seed")
    if not args.first or not args.rehearsal:
        check_previous(args, previous)

    name = manifest["diskImage"]
    if name != f"Lil-Code-{manifest['version']}-{build}-arm64.dmg":
        raise ValueError("Disk image filename must match the version and build")
    source = args.package / name
    if source.is_symlink() or not source.is_file() or not 0 < source.stat().st_size <= MAX_IMAGE:
        raise ValueError("Expected a local disk image")
    image = output / name
    shutil.copyfile(source, image)
    checksum = bundle.sha256(image)
    if checksum != manifest["diskImageSHA256"]:
        raise ValueError("Disk image differs from its manifest")
    if args.rehearsal:
        with notary.mounted(image) as root:
            actual = bundle.verify(root / bundle.APP)
    else:
        if not re.fullmatch("[A-Z0-9]{10}", args.team_id) or args.team_id != manifest["teamID"]:
            raise ValueError("Unexpected Developer ID team")
        actual = notary.verify_dmg(image, args.team_id)
    verified = dict(actual, diskImage=name, diskImageSHA256=checksum)
    if not args.rehearsal:
        submission = manifest["notarizationID"]
        if not isinstance(submission, str):
            raise ValueError("Missing notarization ID")
        verified.update(teamID=args.team_id, notarizationID=str(UUID(submission)))
    if manifest != verified or any(type(manifest[k]) is not type(v) for k, v in verified.items()):
        raise ValueError("Mounted app differs from the supplied release manifest")

    tool = scratch / "sign_update"
    shutil.copyfile(args.sparkle_bin / "sign_update", tool)
    if bundle.sha256(tool) != SIGN_UPDATE_SHA256:
        raise ValueError("Use bin/sign_update from the pinned Sparkle 2.11.0 SwiftPM archive")
    tool.chmod(0o700)
    update = Update(manifest["version"], build, previous, manifest["diskImageSHA256"],
                    image.stat().st_size, sign(tool, seed, image))
    update.verify_image(image, args.public_key)
    candidate = output / "candidate.xml"
    candidate.write_bytes(update.xml(args))
    sign(tool, seed, candidate)
    if verify_feed(candidate.read_bytes(), args) != update:
        raise ValueError("Signed candidate differs from the verified package")
    (output / "manifest.json").write_text(json.dumps(verified, indent=2, sort_keys=True) + "\n")
    return update.url(args)


def handoff(args, scratch, output):
    with (args.stage / "candidate.xml").open("rb") as stream:
        data = stream.read(MAX_FEED + 1)
    update = verify_feed(data, args)
    if args.rehearsal_download:
        update.verify_image(args.rehearsal_download, args.public_key)
    else:
        download = scratch / update.filename
        with download.open("xb") as target:
            get(update.url(args), target, update.size)
        update.verify_image(download, args.public_key)
        check_previous(args, update.previous)
    (output / "appcast.xml").write_bytes(data)
    return args.feed_url


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    commands = parser.add_subparsers(dest="command", required=True)
    prepare = commands.add_parser("stage", allow_abbrev=False)
    finish = commands.add_parser("handoff", allow_abbrev=False)
    for command in (prepare, finish):
        command.add_argument("--public-key", required=True)
        command.add_argument("--feed-url", required=True)
        command.add_argument("--download-prefix", required=True)
        command.add_argument("--output", required=True, type=Path)
    prepare.add_argument("--package", required=True, type=Path)
    prepare.add_argument("--sparkle-bin", required=True, type=Path)
    identity = prepare.add_mutually_exclusive_group(required=True)
    identity.add_argument("--team-id")
    identity.add_argument("--rehearsal", action="store_true")
    previous = prepare.add_mutually_exclusive_group(required=True)
    previous.add_argument("--first", action="store_true")
    previous.add_argument("--previous-live", action="store_true")
    previous.add_argument("--previous", type=Path, help="Local signed feed for an offline rehearsal only")
    finish.add_argument("--stage", required=True, type=Path)
    finish.add_argument("--rehearsal-download", type=Path, help="Local .invalid rehearsal image only")
    args = parser.parse_args()
    # A caller piping from CI may also have exported the seed. Do not allow
    # unrelated verification tools to inherit a copy.
    os.environ.pop("SPARKLE_PRIVATE_ED_KEY", None)

    rehearsal = args.rehearsal if args.command == "stage" else args.rehearsal_download is not None
    bundle.validate_url(args.feed_url, rehearsal=rehearsal)
    bundle.validate_url(args.download_prefix, rehearsal=rehearsal, prefix=True)
    bundle.validate_key(args.public_key)
    destination = bundle.check_output(args.output)
    source = args.package if args.command == "stage" else args.stage
    if source.resolve() in destination.parents:
        raise ValueError("Keep output separate from input")
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        scratch = Path(tmp)
        output = scratch / "output"
        output.mkdir(mode=0o700)
        action = stage if args.command == "stage" else handoff
        url = action(args, scratch, output)
        output.rename(bundle.check_output(destination))
    print(f"Verified {args.command} for {url}. Nothing published.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, ET.ParseError, subprocess.CalledProcessError,
            http.client.HTTPException) as error:
        sys.exit(f"Appcast failed: {error}")
