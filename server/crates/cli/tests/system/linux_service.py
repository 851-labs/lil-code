"""Opt-in real systemd check for a disposable Linux VM and fresh user only."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import select
import shlex
import stat
import subprocess
import sys
import tempfile
import termios
import time
from urllib.parse import urlsplit


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--disposable-vm", action="store_true", required=True)
    for agent in ("codex", "claude"):
        parser.add_argument("--" + agent, type=Path, help="Trusted executable for offline metadata checks")
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    if not __debug__ or not sys.platform.startswith("linux") or os.geteuid() == 0:
        parser.error("Use an ordinary Linux account and Python 3.11+ without -O")
    home = Path.home()
    binary = args.binary.resolve(strict=True)
    providers = {name: path.resolve(strict=True) for name in ("codex", "claude")
                 if (path := getattr(args, name))}
    flags = [arg for name, path in providers.items() for arg in ("--" + name, path)]
    root = home / ".local/lib/miso"
    unit = home / ".config/systemd/user/miso.service"
    runtime = Path(os.environ["XDG_RUNTIME_DIR"]) / "miso"
    if any(os.path.lexists(path) for path in (root, unit, runtime)):
        parser.error("Use a fresh disposable account with no Miso service files")

    env = {"PATH": "/usr/bin:/bin", "HOME": str(home),
           "XDG_RUNTIME_DIR": str(runtime.parent), "LANG": "C"}
    password = secrets.token_urlsafe(32).encode()
    tokens = [password]

    def cli(*command, stdin=None, fail=False):
        result = subprocess.run([binary, "service", *command], env=env, input=stdin,
                                capture_output=True, timeout=150, check=False)
        assert all(token not in result.stdout + result.stderr for token in tokens)
        if (result.returncode != 0) != fail:
            raise RuntimeError(f"Unexpected result for service {command[0]} ({result.returncode})")
        return result.stdout + result.stderr

    def logs():
        # Some VM users can run systemd services but cannot read a journal.
        # Check that independently, without reading any unfiltered entries.
        probe = subprocess.run(
            ["/usr/bin/journalctl", "--user", "--no-pager", "--unit", unit.name, "-n", "0"],
            env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=5, check=False,
        )
        if probe.returncode:
            assert b"insufficient permissions" in probe.stderr
            assert cli("logs", fail=True).strip() == b"Error: Cannot read this user's journal"
            print("Verified restricted journal access")
            return
        for _ in range(20):
            if b"Miso is listening on loopback" in cli("logs").splitlines():
                print("Verified service readiness in the user journal")
                return
            time.sleep(0.1)
        raise AssertionError("No service readiness message in the user journal")

    def attach(session):
        master, slave = os.openpty()
        try:
            previous = termios.tcgetattr(slave)
            cmd = [binary, "service", "terminal", "attach", session]
            with subprocess.Popen(cmd, stdin=slave, stdout=slave, stderr=slave, env=env,
                                  start_new_session=True) as child:
                try:
                    seen = bytearray()
                    for marker in [b"Ctrl-] to detach", b"miso service terminal attach "]:
                        while marker not in seen:
                            assert len(seen) < 65536 and select.select([master], [], [], 10)[0]
                            seen.extend(os.read(master, 4096))
                        if marker.startswith(b"Ctrl"):
                            os.write(master, b"")
                    assert child.wait(timeout=10) == 0
                    assert all(token not in seen for token in tokens)
                    assert termios.tcgetattr(slave) == previous
                finally:
                    if child.poll() is None:
                        child.kill()
        finally:
            os.close(master)
            os.close(slave)

    def healthy():
        ready = runtime / "ready.json"
        assert stat.S_IMODE(ready.stat().st_mode) == 0o600
        assert stat.S_IMODE(runtime.stat().st_mode) == 0o700
        data = json.loads(ready.read_text())
        token = data["token"].encode()
        assert token and token not in tokens
        tokens.append(token)
        address = urlsplit(data["url"])
        assert address.hostname == "127.0.0.1"
        connection = http.client.HTTPConnection(address.hostname, address.port, timeout=5)
        connection.request("POST", "/v1/server.hello", body=b"{}")
        assert connection.getresponse().status == 401
        connection.close()
        status = json.loads(cli("status"))
        assert status["enabled"] and status["healthy"] and status["pid"] == data["pid"]
        assert status["apiVersion"] == 1 and status["version"]
        return json.loads(cli("api", "call", "server.hello"))["deviceId"]

    with tempfile.TemporaryDirectory(dir=home) as folder:
        scratch = Path(folder)
        profile = scratch / "private profile"
        cli("install", "--profile", profile, "--passphrase-stdin", *flags, stdin=password + b"\n")
        try:
            identity = healthy()
            diagnostics = json.loads(cli("diagnostics"))
            assert diagnostics["unitMatches"] and diagnostics["encryptedCredentialPresent"]
            assert isinstance(diagnostics["sandboxAvailable"], bool)
            for document in (unit, root / "profile.cred", root / "service.json"):
                assert password not in document.read_bytes()
            logs()
            cli("install", "--profile", profile, "--passphrase-stdin",
                stdin=password + b"\n", fail=True)

            def api(method, **params):
                return json.loads(cli("api", "call", method, json.dumps(params)))

            def check_providers():
                for agent in providers:
                    # No network grant or account binding in this service test.
                    info = api("agent.inspect", agent=agent)
                    assert info["available"] and info["version"]
                    assert not info["ready"] and info["status"] == "accountRequired"

            check_providers()
            checkout = scratch / "checkout"
            checkout.mkdir()
            project = api("project.register", requestId="register", path=str(checkout),
                          trusted=True)["projectId"]
            terminal = api("terminal.open", projectId=project, requestId="open")
            try:
                attach(terminal["terminalId"])
                cli("restart", fail=True)
                assert json.loads(cli("status"))["healthy"]
            finally:
                api("terminal.close", terminalId=terminal["terminalId"], requestId="close")
            receipt = api("thread.start", projectId=project, requestId="start",
                          agent="fake", access="read", prompt="wait")
            try:
                cli("stop", fail=True)
                assert json.loads(cli("status"))["healthy"]
            finally:
                api("turn.cancel", requestId="stop", **receipt)
            for _ in range(50):
                history = api("thread.read", threadId=receipt["threadId"])
                if history["thread"]["status"] == "cancelled":
                    break
                time.sleep(0.1)
            assert history["thread"]["status"] == "cancelled"
            # Explicit clean restarts must still work after crossing the
            # unit's three-start limit for automatic crash recovery.
            for _ in range(4):
                cli("restart")
                assert healthy() == identity
            reopened = api("thread.read", threadId=receipt["threadId"])
            assert reopened.pop("cursor") != history.pop("cursor")
            assert reopened == history
            check_providers()
            cli("upgrade", "--artifact", binary, "--sha256", "0" * 64, fail=True)
            assert json.loads(cli("status"))["healthy"]

            # This local wrapper runs the same test build with a distinct digest.
            image = scratch / "new"
            image.write_text("#!/bin/sh\nexec " + shlex.quote(str(binary)) + ' "$@"\n')
            cli("upgrade", "--artifact", image, "--sha256", digest(image))
            assert digest(root / "miso") == digest(image)
            assert healthy() == identity
            check_providers()
            cli("rollback")
            assert digest(root / "miso") == digest(binary)
            assert healthy() == identity

            # A compatible executable which intentionally fails during startup.
            broken = scratch / "broken"
            broken.write_text("#!/bin/sh\n"
                              'test "$*" = "service compatibility" || exit 1\n'
                              'echo "miso service/1 profile/1 api/1"\n')
            response = cli("upgrade", "--artifact", broken, "--sha256", digest(broken), fail=True)
            assert b"restored and healthy" in response
            assert digest(root / "miso") == digest(binary)
            assert healthy() == identity
            cli("stop")
            assert not (runtime / "ready.json").exists()
            cli("start")
            assert healthy() == identity
            check_providers()
        finally:
            cli("uninstall")
            assert not unit.exists()
            root.rmdir()  # Must be empty, including after a failed check.
        assert (profile / "state.sqlite").is_file()
    print("Linux user-service checks passed")


if __name__ == "__main__":
    main()
