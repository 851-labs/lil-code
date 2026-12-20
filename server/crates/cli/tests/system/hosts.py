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

# Local and peer paths are relative to the same Cargo workspace. Keep the
# script and fixture locations together so SSH and Lima run the same checks.
HERE = Path(__file__).resolve().parent
WORKSPACE = HERE.parents[3]  # crates/cli/tests/system
FIXTURES = HERE.parent / "fixtures"


def peer_path(args, local):
    return args.peer_dir / Path(local).resolve().relative_to(WORKSPACE)


def scratch():
    folder = WORKSPACE / "target"
    folder.mkdir(exist_ok=True)
    # Project registration records a canonical path. The peer's Cargo
    # target directory can itself be a symlink to another volume.
    return folder.resolve(strict=True)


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
        "account.save", name="Peer fixture", agent="codex", auth="apiKey", credential="synthetic-peer-check"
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


def arguments(description, allow_local=False, *, provider=False, stdio_only=False, linux_provider=False):
    """Consistent peer selection for all headless device tests."""
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/lil-code"))
    if not stdio_only:
        parser.add_argument("--local", default="127.0.0.1")
        parser.add_argument("--peer", default="127.0.0.1")
    parser.add_argument("--peer-dir", type=Path, help="Absolute server directory on the peer")
    parser.add_argument("--peer-binary", type=Path, default=Path("target/debug/lil-code"))
    transport = parser.add_mutually_exclusive_group()
    transport.add_argument("--ssh-config")
    transport.add_argument("--lima", action="store_true", help="Use a local Lima instance as host")
    if provider or linux_provider:
        parser.add_argument("--managed", action="store_true", help="Run detached servers on both machines")
        parser.add_argument("--allow-inference", action="store_true", required=True)
        parser.add_argument("--agent", choices=("codex", "claude"), required=True)
        executables = parser.add_mutually_exclusive_group(required=True)
        executables.add_argument("--executable", type=Path, help="Use the local host's provider")
        if linux_provider:
            executables.add_argument("--linux-executable", type=Path,
                                     help="Send an Iroh turn to this Linux provider with --managed")
        parser.add_argument("--model")
    parser.add_argument("host", nargs="?", help="SSH host or Lima instance")
    args = parser.parse_args()
    if linux_provider and args.linux_executable and (
            not args.managed or not args.linux_executable.is_absolute()):
        parser.error("--linux-executable needs --managed and an absolute executable path on Linux")
    if stdio_only:
        if not args.host or args.host.startswith("-") or not args.peer_dir or not args.peer_dir.is_absolute():
            parser.error("Supply a test host and its absolute --peer-dir")
        return args
    if not args.host:
        if not allow_local or args.lima or args.ssh_config or args.peer_dir:
            parser.error("Supply the remote host and its absolute --peer-dir")
        if args.local != "127.0.0.1" or args.peer != "127.0.0.1":
            parser.error("Single-machine tests use loopback only")
        return args
    networks = tuple(ipaddress.IPv4Network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))
    for addr in (args.local, args.peer):
        try:
            ip = ipaddress.IPv4Address(addr)
        except ipaddress.AddressValueError:
            parser.error("Use private IPv4 addresses")
        if not any(ip in network for network in networks):
            parser.error("Use private LAN addresses")
    if (args.local == args.peer or not args.peer_dir or not args.peer_dir.is_absolute()
            or args.host.startswith("-")):
        parser.error("Use distinct addresses, an absolute remote path and a valid host")
    return args


def commands(args, script, local_extra=(), remote_extra=()):
    local = [sys.executable, "-I", "-B", script, "worker",
             str(args.binary.resolve(strict=True)), args.local, *local_extra]
    if not args.host:
        return local, [sys.executable, "-I", "-B", script, "worker",
                       str(args.binary.resolve(strict=True)), args.peer, *remote_extra]
    command = ["python3", "-I", "-B", str(peer_path(args, script)), "worker",
               str(args.peer_dir / args.peer_binary), args.peer, *remote_extra]
    return local, host_command(args, command)


def host_command(args, command):
    if args.lima:
        remote = ["limactl", "--tty=false", "shell", "--workdir=/tmp", args.host, "--", *command]
    else:
        remote = ["ssh", "-T", "-o", "BatchMode=yes", "-o", "ForwardAgent=no", "-o", "ClearAllForwardings=yes"]
        if args.ssh_config:
            remote.extend(["-F", args.ssh_config])
        remote.extend(["--", args.host, shlex.join(command)])
    return remote


def main():
    args = arguments(__doc__)
    local, remote = commands(args, __file__)
    with contextlib.ExitStack() as stack:
        owner = stack.enter_context(Peer(local, args.local))
        forwarder = stack.enter_context(Peer(remote, args.peer))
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
