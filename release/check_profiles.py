"""Check a clean profile break using two verified, incompatible Mac helpers."""

import argparse
from pathlib import Path
import secrets
import subprocess
import tempfile

from bundle import require, sha256
from rehearse import Service, environment, exercise, history, restore


def database(home):
    files = {p.name: sha256(p) for p in (home / "profile").glob("state.sqlite*")}
    require("state.sqlite" in files, "Missing database after service shutdown")
    return files


def check_refusal(home, other, password, reason):
    before = database(home)
    # A foreground server exits on refusal. A successful open is a failure,
    # even if it would leave the original data readable. Never log its token.
    result = subprocess.run(
        [other, "serve", "--profile", home / "profile", "--port", "0",
         "--passphrase-stdin", "--print-token"],
        input=(password + "\n").encode(), capture_output=True,
        cwd=home, env=environment(home), timeout=30,
    )
    require(result.returncode > 0 and not result.stdout and reason in result.stderr,
            "Expected an explicit profile version refusal")
    require(database(home) == before, "Incompatible helper changed a clean database")


def check_one(home, binary, other, reason):
    home.mkdir(mode=0o700)
    project = home / "project"
    project.mkdir()
    password = secrets.token_urlsafe(32)
    service = Service(binary, home)
    with service.running(password):
        requests = exercise(service, project)
        saved = history(service)
        previous = service.ready
    check_refusal(home, other, password, reason)
    with service.running(password):
        restore(service, previous, saved, requests)
    return previous["deviceId"]


def check(older, current):
    with tempfile.TemporaryDirectory(prefix="lil-code-profiles-") as directory:
        root = Path(directory).resolve()
        old_device = check_one(root / "previous", older, current, b"earlier data format")
        new_device = check_one(root / "current", current, older, b"needs a newer version")
        require(old_device != new_device, "Expected independent devices")
    print("Both helpers refused the other profile, preserved clean databases and reopened their own history")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--older", type=Path, required=True)
    parser.add_argument("--current", type=Path, required=True)
    args = parser.parse_args()
    check(args.older.resolve(strict=True), args.current.resolve(strict=True))
