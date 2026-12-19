"""Wrap only the staged preview in a password-protected disk image for private handoff."""

import argparse
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tempfile

import bundle
from bundle import require


def seal(stage: Path, output: Path, password: bytes):
    require(re.fullmatch(rb"[0-9a-f]{64}", password), "Expected a random 64-digit hex password")
    output = bundle.check_output(output)
    require(output.suffix == ".dmg" and stage.resolve() not in output.parents,
            "Choose a separate .dmg output")
    require(stage.is_dir() and not stage.is_symlink()
            and all(p.is_file() and not p.is_symlink() for p in stage.iterdir()),
            "Unsafe staged content")
    manifest = json.loads((stage / "manifest.json").read_bytes())
    name = manifest["diskImage"]
    require(re.fullmatch(r"Lil-Code-[0-9]+\.[0-9]+\.[0-9]+-[0-9]+-arm64\.dmg", name)
            and {p.name for p in stage.iterdir()} == {name, "candidate.xml", "manifest.json"}
            and bundle.sha256(stage / name) == manifest["diskImageSHA256"],
            "Only the verified image, manifest and signed candidate may be transferred")
    with tempfile.TemporaryDirectory(dir=output.parent) as scratch:
        image = Path(scratch) / "preview.dmg"
        hdiutil = "/usr/bin/hdiutil"
        subprocess.run([hdiutil, "create", "-srcfolder", stage, "-volname", "Lil Code Handoff",
                        "-fs", "HFS+", "-format", "UDZO", "-encryption", "AES-256", "-stdinpass",
                        "-nospotlight", image], input=password, check=True, capture_output=True)
        info = plistlib.loads(subprocess.check_output([hdiutil, "isencrypted", "-plist", image]))
        require(info.get("encrypted") is True, "Handoff must be encrypted")
        subprocess.run([hdiutil, "verify", "-stdinpass", image], input=password, check=True,
                       capture_output=True)
        image.rename(bundle.check_output(output))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    os.environ.pop("PREVIEW_ARTIFACT_PASSWORD", None)
    require(not sys.stdin.isatty(), "Supply the handoff password through stdin")
    seal(args.stage, args.output, sys.stdin.buffer.read(66).rstrip(b"\n"))
