"""Opt-in two-host server check. Both machines need Python, Git and a Lil Code binary."""

import argparse
import contextlib
import http.client
import ipaddress
import json
from pathlib import Path
import secrets
import select
import shlex
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit
import uuid


def worker(binary, bind):
    # Only the authenticated QUIC endpoint leaves loopback. Keep profile secrets
    # on this machine, including when the controller runs through SSH.
    with tempfile.TemporaryDirectory(prefix="lil-code-peer-") as directory:
        root = Path(directory)
        password = secrets.token_urlsafe(24).encode() + b"\n"
        child = None
        try:
            for raw in sys.stdin:
                method, params = json.loads(raw)
                if method == "start":
                    args = [
                        binary,
                        "serve",
                        "--profile",
                        str(root / "profile"),
                        "--passphrase-stdin",
                        "--print-token",
                        "--peer-bind",
                        bind + ":0",
                    ]
                    assert child is None
                    child = subprocess.Popen(args, env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
                    child.stdin.write(password)
                    child.stdin.close()
                    result = json.loads(child.stdout.readline())
                    url = urlsplit(result["url"])
                    assert url.hostname == "127.0.0.1"
                    headers = {
                        "Authorization": "Bearer " + result["token"],
                        "Content-Type": "application/json",
                    }
                    answer = {}
                elif method == "stop":
                    child.terminate()
                    status = child.wait(40)
                    assert status == 0
                    child = None
                    answer = {}
                else:
                    with contextlib.closing(
                        http.client.HTTPConnection("127.0.0.1", url.port, timeout=30)
                    ) as client:
                        client.request("POST", "/v1/" + method, json.dumps(params).encode(), headers)
                        answer = json.load(client.getresponse())
                print(json.dumps(answer), flush=True)
        finally:
            if child is not None and child.poll() is None:
                child.terminate()
                child.wait(40)


class Peer:
    def __init__(self, command, address):
        self.proc = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.address = address

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        with contextlib.suppress(BrokenPipeError):
            self.proc.stdin.close()
        try:
            status = self.proc.wait(45)
            if not any(exc):
                assert status == 0
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
            raise

    def call(self, method, **params):
        self.proc.stdin.write(json.dumps([method, params]).encode() + b"\n")
        self.proc.stdin.flush()
        if not select.select([self.proc.stdout], [], [], 50)[0]:
            raise RuntimeError(method + " timed out")
        result = self.proc.stdout.readline()
        if not result:
            raise RuntimeError(method + " helper exited")
        assert b"synthetic-peer-check" not in result
        return json.loads(result)

    def change(self, method, **params):
        result = self.call(method, requestId=uuid.uuid4().hex, **params)
        assert "error" not in result, (method, result.get("error", {}).get("code"))
        return result

    def start(self):
        self.call("start")
        group = self.call("device.list")
        identity = group["deviceId"]
        addr = next(item["address"] for item in group["devices"] if item["deviceId"] == identity)
        assert addr.split(":")[0] == self.address
        assert getattr(self, "identity", identity) == identity
        self.identity = identity

    def until(self, method, ready, **params):
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            value = self.call(method, **params)
            if "error" not in value and ready(value):
                return value
            time.sleep(0.15)
        raise RuntimeError("No convergence for " + method)


def scenario(owner, forwarder, replica, folder):
    owner.start()
    forwarder.start()
    replica.start()
    assert len({p.identity for p in (owner, forwarder, replica)}) == 3
    for peer in forwarder, replica:
        invite = owner.change("device.invite")
        peer.change("device.join", code=invite["code"])
    forwarder.until(
        "device.list",
        lambda x: any(d["deviceId"] == replica.identity and d["lastSync"] for d in x["devices"]),
    )
    replica.call("stop")
    print("Paired three independent devices")
    account = owner.change(
        "account.save", name="Peer fixture", agent="codex", credential="synthetic-peer-check"
    )
    assert account["credentialStatus"] == "apiKey"
    owner.change("preferences.set", key="theme", value="dark")
    forwarder.until("account.list", lambda x: account in x["accounts"])
    forwarder.until("preferences.read", lambda x: x["theme"] == "dark")
    subprocess.run(
        ["/usr/bin/git", "init", "--quiet", "--template="],
        cwd=folder,
        env={"GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"},
        check=True,
    )
    project = owner.change("project.register", path=folder, trusted=True)
    turn = owner.change(
        "thread.start", projectId=project["projectId"], agent="fake", access="edit", prompt="ask"
    )
    query = {"threadId": turn["threadId"]}
    waiting = owner.until("thread.read", lambda x: x["pending"], **query)
    remote = forwarder.until("thread.read", lambda x: x["thread"]["status"] == "waiting", **query)
    assert remote["pending"] == [] and remote["thread"]["path"] is None
    choice = dict(**turn, approvalId=waiting["pending"][0]["approvalId"], decision="allowOnce")
    denied = forwarder.call("approval.respond", requestId=uuid.uuid4().hex, **choice)
    assert denied["error"]["code"] == "wrong_owner"
    (Path(folder) / "review.txt").write_text("test patch\n")
    owner.change("approval.respond", **choice)
    completed = owner.until("thread.read", lambda x: x["thread"]["status"] == "completed", **query)
    patch = owner.call("changes.diff", **query)
    assert patch["available"] and patch["files"]
    forwarder.until("changes.diff", lambda x: x == patch, **query)
    forwarder.until(
        "thread.read",
        lambda x: x["turns"] == completed["turns"] and x["items"] == completed["items"],
        **query
    )
    print("Cross-host history, owner-only approval, credentials and saved patch verified")
    owner.call("stop")
    forwarder.call("stop")
    replica.start()
    replica.change("preferences.set", key="shortcut.stop", value="esc")
    forwarder.start()
    replica.until("account.list", lambda x: account in x["accounts"])
    replica.until("changes.diff", lambda x: x == patch, **query)
    replica.until("thread.read", lambda x: x["items"] == completed["items"], **query)
    prefs = replica.until(
        "preferences.read", lambda x: x["theme"] == "dark" and x["shortcuts"].get("stop") == "esc"
    )
    forwarder.until("preferences.read", lambda x: x == prefs)
    replica.call("stop")
    owner.start()
    owner.until("preferences.read", lambda x: x == prefs)
    print("Restarted peer forwarded history and offline settings between non-overlapping sessions")
    owner.change("device.revoke", deviceId=replica.identity)
    forwarder.until("device.list", lambda x: replica.identity in x["revoked"])
    forwarder.change("preferences.set", key="theme", value="light")
    owner.until("preferences.read", lambda x: x["theme"] == "light")
    replica.start()
    deadline = time.monotonic() + 4
    while time.monotonic() < deadline:
        assert replica.call("preferences.read")["theme"] == "dark"
        time.sleep(0.2)
    print("Removed replica no longer received updates")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--local", required=True)
    parser.add_argument("--peer", required=True)
    parser.add_argument(
        "--peer-dir", required=True, type=Path, help="Absolute server directory on the SSH host"
    )
    parser.add_argument("--peer-binary", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--ssh-config")
    parser.add_argument("host")
    args = parser.parse_args()
    for addr in args.local, args.peer:
        ip = ipaddress.IPv4Address(addr)
        if ip.is_loopback or not ip.is_private or ip.is_multicast or ip.is_reserved or ip.is_unspecified:
            raise SystemExit("Use two private non-loopback addresses")
    if args.local == args.peer or not args.peer_dir.is_absolute():
        raise SystemExit("Use distinct addresses and an absolute remote path")
    local = [
        sys.executable,
        "-B",
        "-I",
        __file__,
        "worker",
        str(args.binary.resolve(strict=True)),
        args.local,
    ]
    ssh = ["ssh", "-T", "-o", "BatchMode=yes", "-o", "ForwardAgent=no", "-o", "ClearAllForwardings=yes"]
    if args.ssh_config:
        ssh.extend(["-F", args.ssh_config])
    command = [
        "python3",
        "-B",
        "-I",
        str(args.peer_dir / "tests/hosts.py"),
        "worker",
        str(args.peer_dir / args.peer_binary),
        args.peer,
    ]
    ssh.extend(["--", args.host, shlex.join(command)])
    with contextlib.ExitStack() as stack:
        owner = stack.enter_context(Peer(local, args.local))
        forwarder = stack.enter_context(Peer(ssh, args.peer))
        replica = stack.enter_context(Peer(local, args.local))
        with tempfile.TemporaryDirectory(prefix="lil-checkout-") as folder:
            scenario(owner, forwarder, replica, folder)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
