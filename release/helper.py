"""Build the embedded helper from a Git snapshot and test a private loopback profile."""

import argparse
import http.client
import json
import os
import platform
import re
import secrets
import select
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

import bundle


def export_source(revision: str, root: Path) -> None:
    bundle.require(re.fullmatch(r"[0-9a-f]{40}", revision), "Specify the full Git commit ID")
    git = ["/usr/bin/git", "--no-replace-objects", "-C", bundle.ROOT]
    kind = subprocess.check_output([*git, "cat-file", "-t", revision], text=True).strip()
    bundle.require(kind == "commit", "Use a commit, not a tag or tree")
    # The package never consumes ignored files, local products or uncommitted edits.
    with tempfile.TemporaryFile() as archive:
        subprocess.run([*git, "archive", revision, "LICENSE", "server", "macos"],
                       stdout=archive, check=True)
        archive.seek(0)
        subprocess.run(["/usr/bin/tar", "-xf", "-", "-C", root], stdin=archive, check=True)


def build_env(root: Path) -> dict:
    bundle.require(platform.system() == "Darwin" and platform.machine() == "arm64",
                   "Use a native Apple silicon Mac")
    env = {k: os.environ[k] for k in ("HOME", "PATH", "TMPDIR", "DEVELOPER_DIR", "RUSTUP_HOME")
           if k in os.environ}
    env["SDKROOT"] = subprocess.check_output(
        ["/usr/bin/xcrun", "--sdk", "macosx", "--show-sdk-path"], env=env, text=True).strip()
    # Do not inherit OpenSSL, linker or signing overrides. SQLCipher uses Apple frameworks.
    env["MACOSX_DEPLOYMENT_TARGET"] = bundle.MINIMUM
    env["CARGO_ENCODED_RUSTFLAGS"] = (
        f"--remap-path-prefix={Path.home()}=/build\x1f--remap-path-prefix={root}=/source"
    )
    return env


def build(root: Path, env: dict) -> tuple:
    server = root / "server"
    target = "aarch64-apple-darwin"
    command = ["cargo", "build", "--locked", "--release", "--target", target,
               "--bin", "lil-code"]
    subprocess.run(command, check=True, env=env, cwd=server)
    executable = server / "target" / target / "release/lil-code"
    bundle.inspect_binary(executable)
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=server, env=env))
    versions = [entry["version"] for entry in metadata["packages"] if entry["name"] == "lil-code"]
    bundle.require(len(versions) == 1, "Expected a single lil-code CLI package")
    return executable, versions[0]


def smoke(executable: Path, expected_version: str) -> None:
    """Start only the newly built executable. Keep tokens off argv, stderr and disk."""
    bundle.require(not executable.is_symlink() and executable.is_file(), "Expected the built helper")
    with tempfile.TemporaryDirectory(prefix="lil-code-smoke-") as base:
        env = {"HOME": base, "TMPDIR": base, "PATH": "/usr/bin:/bin"}
        version = subprocess.check_output([executable, "--version"], env=env,
                                          cwd=base, text=True, timeout=15)
        bundle.require(version.strip() == "lil-code " + expected_version, "Wrong helper version")
        command = [executable, "serve", "--profile", Path(base) / "profile", "--port", "0",
                   "--passphrase-stdin", "--print-token"]
        with subprocess.Popen(command, env=env, cwd=base, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
            try:
                process.stdin.write(secrets.token_urlsafe(32).encode() + b"\n")
                process.stdin.close()
                ready, _, _ = select.select([process.stdout], [], [], 30)
                bundle.require(ready, "Timed out waiting for bundled helper")
                startup = json.loads(process.stdout.readline(8192))
                url = urlsplit(startup["url"])
                bundle.require(url.scheme == "http" and url.hostname == "127.0.0.1" and url.port,
                               "Expected private loopback listener")
                client = http.client.HTTPConnection("127.0.0.1", url.port, timeout=10)
                try:
                    client.request("POST", "/v1/server.hello", body=b"{}", headers={
                        "Content-Type": "application/json",
                        "Authorization": "Bearer " + startup["token"],
                    })
                    response = client.getresponse()
                    bundle.require(response.status == 200, "Authenticated helper request failed")
                    hello = json.loads(response.read())
                    bundle.require(hello["version"] == 1 and hello["deviceId"],
                                   "Expected HTTP v1 and a device identity")
                finally:
                    client.close()
            finally:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    raise
            bundle.require(process.returncode == 0, "Bundled helper failed to stop cleanly")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--revision", required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="lil-code-helper-") as directory:
        source = Path(directory).resolve()
        export_source(args.revision, source)
        binary, version = build(source, build_env(source))
        smoke(binary, version)
        print(f"Verified lil-code {version} from {args.revision} (arm64, macOS {bundle.MINIMUM})")
