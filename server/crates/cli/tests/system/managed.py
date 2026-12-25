"""Private CLI controller for disposable system tests. Never export the owner token."""

from contextlib import ExitStack, contextmanager
import json
from pathlib import Path
import re
import secrets
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit


class Rejected(RuntimeError):
    """Keep the public error code, never return raw CLI diagnostics."""
    def __init__(self, method, code):
        super().__init__(method + " returned " + code)
        self.code = code


@contextmanager
def instance(binary, path, password, flags=()):
    profile = path / "profile"
    control = {"controlKey": secrets.token_urlsafe(32)}

    def invoke(action, *args, data=None, body=b"", timeout=65):
        # Each operation uses a new process. Launcher output and private input
        # must stay out of diagnostics, process arguments and inherited state.
        line = b"" if data is None else json.dumps(data).encode() + b"\n"
        return subprocess.run([binary, "service", action, "--profile", profile, *args],
                              env={}, cwd=path, input=line + body, capture_output=True, timeout=timeout)

    def result(action, *args, **kwargs):
        response = invoke(action, *args, **kwargs)
        if response.returncode:
            raise RuntimeError("service " + action + " failed")
        return json.loads(response.stdout)

    if result("discover")["state"] != "vacant":
        raise RuntimeError("expected a vacant test profile")
    start = result("ensure", *flags, data=dict(control, passphrase=password.decode()))
    if not start["started"]:
        raise RuntimeError("refusing to manage a pre-existing instance")
    target = ["--instance", start["instanceId"]]

    def owner(method, **params):
        response = invoke("api", *target, "call", method, "-", data=control,
                          body=json.dumps(params).encode())
        if response.returncode:
            match = re.search(rb"HTTP [0-9]+ ([a-z_]+) ", response.stderr)
            if match:
                raise Rejected(method, match.group(1).decode())
            raise RuntimeError("service api failed for " + method)
        return json.loads(response.stdout)

    def join(code):
        """Consume a one-time invitation without an interactive terminal."""
        ack = result("pair", *target, "join", "--code-stdin", data=control, body=code.encode() + b"\n")
        if ack != {"ok": True}:
            raise RuntimeError("Unexpected pairing result")

    def login(device_id, account_id):
        """Open the official provider CLI flow on the controller only."""
        response = invoke("login", *target, "--owner", device_id, "--account", account_id,
                          data=control, timeout=350)
        if response.returncode or b"is connected on the paired Linux machine" not in response.stdout:
            raise RuntimeError("Paired login failed")

    owner.join = join
    owner.login = login

    def stop():
        response = invoke("stop", *target, data=control)
        if response.returncode and b"Service busy" in response.stderr:
            return False
        if response.returncode or json.loads(response.stdout)["state"] != "stopped":
            raise RuntimeError("managed instance did not confirm shutdown")
        return True

    try:
        if urlsplit(start["url"]).hostname != "127.0.0.1":
            raise RuntimeError("expected a loopback service")
        if result("ensure", *flags, data=control) != dict(start, started=False):
            raise RuntimeError("failed to reattach to the managed instance")
        yield owner, start["url"]
    finally:
        # The instance may still be completing a turn after a failed check.
        # Never signal a PID or stop a replacement.
        deadline = time.monotonic() + 130
        while not stop():
            if time.monotonic() > deadline:
                raise RuntimeError("managed test instance remained busy")
            time.sleep(0.2)
        deadline = time.monotonic() + 5
        while result("discover")["state"] != "vacant":
            if time.monotonic() > deadline:
                raise RuntimeError("profile lock was not released")
            time.sleep(0.05)


def worker(binary, address, flags=()):
    """Run a disposable Linux or Mac peer over hosts.Peer's private pipe."""
    with tempfile.TemporaryDirectory(prefix="miso-managed-") as directory, ExitStack() as stack:
        password = secrets.token_urlsafe(32).encode()
        owner = None
        for line in sys.stdin:
            method, params = json.loads(line)
            if method == "start" and owner is None:
                session = instance(binary, Path(directory).resolve(), password,
                                   ["--peer-bind", address + ":0", *flags])
                owner, _ = stack.enter_context(session)
                answer = {}
            elif method == "stop" and owner is not None:
                stack.close()
                owner = None
                answer = {}
            elif owner is not None:
                try:
                    answer = owner(method, **params)
                except Rejected as error:
                    answer = {"error": {"code": error.code}}
            else:
                raise RuntimeError("expected a managed peer launch")
            print(json.dumps(answer), flush=True)


if __name__ == "__main__" and sys.argv[1:2] == ["worker"]:
    worker(*sys.argv[2:])
