"""Check a private Mac preview handoff before making its three verified files available."""

import argparse
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
from uuid import UUID

import appcast
import bundle
import notary
from bundle import require


def _image(*args, password=None):
    return subprocess.run(["/usr/bin/hdiutil", *args], check=True, capture_output=True, input=password)


def _extract(image, destination, name, password):
    require(re.fullmatch(rb"[0-9a-f]{64}", password), "Invalid handoff password format")
    info = plistlib.loads(_image("isencrypted", "-plist", image).stdout)
    require(info.get("encrypted") is True, "Expected an encrypted handoff")
    _image("verify", "-stdinpass", image, password=password)
    volume = destination.parent / "volume"
    volume.mkdir(mode=0o700)
    try:
        _image("attach", "-readonly", "-nobrowse", "-noautoopen", "-mount", "required",
               "-mountpoint", volume, "-stdinpass", image, password=password)
        require(volume.is_mount() and os.statvfs(volume).f_flag & os.ST_RDONLY,
                "Expected a read-only mount")
        files = {"manifest.json": 16384, "candidate.xml": appcast.MAX_FEED, name: appcast.MAX_IMAGE}
        require({p.name for p in volume.iterdir()} == set(files), "Unexpected handoff contents")
        for filename, limit in files.items():
            path = volume / filename
            require(not path.is_symlink() and path.is_file() and path.stat().st_nlink == 1
                    and 0 < path.stat().st_size <= limit, "Unsafe handoff entry")
            with path.open("rb") as source, (destination / filename).open("xb") as target:
                shutil.copyfileobj(source, target)
    finally:
        if volume.is_mount():
            _image("detach", volume)


def _verify(stage, args):
    update = appcast.verify_feed((stage / "candidate.xml").read_bytes(), args)
    require((update.version, update.build, update.previous)
            == (args.version, int(args.build), int(args.previous_build)), "Unexpected signed version")
    image = stage / update.filename
    update.verify_image(image, args.public_key)
    # Verify the disk image and mounted app independently of the supplied manifest.
    actual = notary.verify_dmg(image, args.team_id)
    expected = dict(revision=args.revision, version=args.version, build=update.build,
                    previousBuild=update.previous, feedURL=args.feed_url, publicEDKey=args.public_key,
                    bundleIdentifier=bundle.BUNDLE_ID, sparkleVersion=bundle.SPARKLE)
    require(all(actual[k] == value for k, value in expected.items()), "Unexpected release settings")
    manifest = json.loads((stage / "manifest.json").read_bytes())
    verified = dict(actual, diskImage=image.name, diskImageSHA256=update.sha256, teamID=args.team_id,
                    notarizationID=str(UUID(manifest["notarizationID"])))
    require(manifest == verified and all(type(manifest[k]) is type(v) for k, v in verified.items()),
            "Handoff manifest mismatch")
    return update


def verify(args, password):
    bundle.validate_version(args.revision, args.version, args.build, args.previous_build)
    bundle.validate_url(args.feed_url)
    bundle.validate_url(args.download_prefix, prefix=True)
    bundle.validate_key(args.public_key)
    require(re.fullmatch(r"[A-Z0-9]{10}", args.team_id), "Invalid Developer ID team")
    require(not args.image.is_symlink() and args.image.is_file()
            and 0 < args.image.stat().st_size <= 2 * appcast.MAX_IMAGE, "Expected a local disk image")
    output = bundle.check_output(args.output)
    with tempfile.TemporaryDirectory(prefix=".lil-code-unseal-", dir=output.parent) as tmp:
        root = Path(tmp)
        image = root / "handoff.dmg"
        shutil.copyfile(args.image, image)
        if args.image_sha256:
            require(bundle.sha256(image) == args.image_sha256, "Unexpected encrypted image SHA-256")
        stage = root / "stage"
        stage.mkdir(mode=0o700)
        name = f"Lil-Code-{args.version}-{args.build}-arm64.dmg"
        _extract(image, stage, name, password)
        update = _verify(stage, args)
        stage.rename(bundle.check_output(output))
    return update


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--image-sha256", help="Optional digest of the encrypted DMG, not the ZIP")
    parser.add_argument("--output", type=Path, required=True, help="New private directory outside the checkout")
    parser.add_argument("--revision", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--build", required=True)
    parser.add_argument("--previous-build", required=True)
    parser.add_argument("--team-id", required=True)
    parser.add_argument("--feed-url", required=True)
    parser.add_argument("--download-prefix", required=True)
    parser.add_argument("--public-key", required=True)
    args = parser.parse_args()
    require(not sys.stdin.isatty(), "Pass the handoff password via stdin")
    password = sys.stdin.buffer.read(66).removesuffix(b"\n")
    update = verify(args, password)
    print(f"Verified Lil Code {update.version} ({update.build}), {update.size} bytes, SHA-256 {update.sha256}")
    print(f"Signed enclosure URL {update.url(args)}")


if __name__ == "__main__":
    # Never forward raw tool errors, user paths or decrypted input.
    try:
        main()
    except Exception:
        sys.exit("Handoff verification failed. No files released.")
