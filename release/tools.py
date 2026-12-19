"""Fetch the same checksum-pinned Sparkle distribution used by SwiftPM."""

import argparse
import subprocess
import tempfile
from pathlib import Path

import bundle


ARCHIVE_SHA256 = "f5328479d1cc4474e22ee872b4bba05f1db736490aedf9edfa50cf07f98a6c15"
ARCHIVE_URL = (f"https://github.com/sparkle-project/Sparkle/releases/download/{bundle.SPARKLE}/"
               "Sparkle-for-Swift-Package-Manager.zip")


def download(output: Path) -> None:
    output = bundle.check_output(output)
    with tempfile.TemporaryDirectory(prefix=".sparkle-", dir=output.parent) as scratch:
        archive = Path(scratch) / "Sparkle.zip"
        subprocess.run(["/usr/bin/curl", "--disable", "--fail", "--location", "--silent",
                        "--show-error", "--proto", "=https", "--max-time", "180",
                        "--max-filesize", "32000000", "--output", archive, ARCHIVE_URL], check=True)
        bundle.require(bundle.sha256(archive) == ARCHIVE_SHA256, "Unexpected Sparkle archive checksum")
        extracted = Path(scratch) / "Sparkle"
        subprocess.run(["/usr/bin/ditto", "-x", "-k", archive, extracted], check=True)
        extracted.rename(bundle.check_output(output))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    download(parser.parse_args().output)
