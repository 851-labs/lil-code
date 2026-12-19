"""Run on each host separately. Only the owner needs a signed-in provider.

Give the owner's single-use invitation privately to the controller on stdin.
The controller has no provider, checkout or shell connection to the owner.
Both sides create and remove their own temporary managed service.
"""

import argparse
from getpass import getpass
import ipaddress
import os
from pathlib import Path
import runpy
import secrets
import stat
import sys
import tempfile
import time

managed = runpy.run_path(str(Path(__file__).with_name("managed.py")))
Rejected = managed["Rejected"]


def wait_for(call, method, ready, *, timeout=100, **params):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            value = call(method, **params)
            if ready(value):
                return value
        except Rejected as error:
            # A receipt can arrive before the first copy of the thread.
            if method != "thread.read" or error.code != "not_found":
                raise
        time.sleep(0.25)
    raise RuntimeError("Timed out waiting for " + method)


def host(call, agent, root):
    folder = root / "demo"
    folder.mkdir(mode=0o700)
    call("project.register", requestId="register", path=str(folder), trusted=True)
    account = call("account.save", requestId="save", agent=agent, name="Iroh test")
    aid = account["accountId"]
    bound = call("account.bind", requestId="bind", accountId=aid, connected=True)
    assert bound["credentialStatus"] == "localLogin"
    if not call("agent.inspect", agent=agent, accountId=aid)["ready"]:
        raise RuntimeError("Sign in on the execution host first")
    print(call("device.invite", requestId="invite")["code"], flush=True)

    # Keep serving until the controller has actually received the last turn.
    wait_for(call, "project.list", lambda v: v["projects"][0]["name"] == "verified", timeout=600)
    group = call("device.list")
    peer, = (d["deviceId"] for d in group["devices"] if d["deviceId"] != group["deviceId"])
    call("device.revoke", requestId="revoke", deviceId=peer)
    # A removed peer cannot send another acknowledgement. Keep the endpoint
    # available briefly so the controller can verify an explicit refusal.
    time.sleep(5)
    thread, = call("thread.list")["threads"]
    assert thread["ownerId"] == group["deviceId"]
    assert thread["accountId"] == aid and thread["agent"] == agent
    result = call("thread.read", threadId=thread["threadId"])
    assert [t["status"] for t in result["turns"]] == ["completed", "completed", "cancelled"]
    call("account.bind", requestId="detach", accountId=aid, connected=False)
    print(agent, "verified one thread and three turns on the execution host", file=sys.stderr)


def verify_turn(call, receipt, owner, expected):
    def finished(view):
        turn = view["turns"][-1]
        return turn["turnId"] == receipt["turnId"] and turn["status"] not in ("running", "stopping")

    view = wait_for(call, "thread.read", finished, threadId=receipt["threadId"])
    assert view["thread"]["ownerId"] == owner and view["thread"]["path"] is None
    assert not view["pending"] and all(item["role"] != "tool" for item in view["items"])
    turn = view["turns"][-1]
    assert turn["status"] == ("cancelled" if expected is None else "completed"), turn["error"]
    if expected is not None:
        reply = "".join(i["text"] for i in view["items"]
                        if i["turnId"] == receipt["turnId"] and i["role"] == "assistant")
        assert reply.strip() == expected


def control(call, agent):
    assert call("agent.inspect", agent=agent)["status"] == "notConfigured"
    code = getpass("Private invitation: ") if sys.stdin.isatty() else sys.stdin.readline().strip()
    call("device.join", requestId="join", code=code)
    group = call("device.list")
    owner = group["founderId"]
    assert owner != group["deviceId"] and len(group["devices"]) == 2
    project, = wait_for(call, "project.list", lambda v: v["projects"])["projects"]
    assert project["path"] is None and not project["trusted"]
    account, = wait_for(call, "account.list", lambda v: v["accounts"])["accounts"]
    assert account["agent"] == agent and account["credentialStatus"] == "reauthenticationRequired"

    marker = "OK_" + secrets.token_hex(5)
    request = dict(requestId="start", ownerId=owner, projectId=project["projectId"],
                   accountId=account["accountId"], agent=agent, access="read",
                   prompt=f"Reply with exactly {marker}. No other text or tools.")
    first = call("remote.thread.start", **request)
    assert call("remote.thread.start", **request) == first
    verify_turn(call, first, owner, marker)
    print(agent, "paired start, duplicate receipt and reply passed", flush=True)

    target = dict(ownerId=owner, threadId=first["threadId"])
    follow = dict(target, requestId="follow",
                  prompt="Repeat your previous answer and append _TWO. No other text or tools.")
    second = call("remote.turn.start", **follow)
    assert call("remote.turn.start", **follow) == second
    verify_turn(call, second, owner, marker + "_TWO")
    last = call("remote.turn.start", **target, requestId="last", prompt="Reply OK. No tools.")
    stop = dict(target, requestId="stop", turnId=last["turnId"])
    assert call("remote.turn.cancel", **stop)["ok"]
    assert call("remote.turn.cancel", **stop)["ok"]
    verify_turn(call, last, owner, None)
    call("project.update", requestId="done", projectId=project["projectId"], name="verified")
    print(agent, "follow-up with context, cancellation and replication passed", flush=True)
    # Only replay the identical request until the owner sees the rename and
    # revokes us. A timeout or unreachable host must never count as a denial.
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        try:
            assert call("remote.thread.start", **request) == first
        except Rejected as error:
            if error.code != "forbidden":
                raise
            print(agent, "revoked controller denied")
            return
        time.sleep(0.25)
    raise RuntimeError("Expected revocation")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=("owner", "controller"))
    parser.add_argument("--agent", required=True, choices=("codex", "claude"))
    parser.add_argument("--bind", type=ipaddress.IPv4Address, required=True)
    parser.add_argument("--executable", type=Path, help="Trusted provider binary on the owner only")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--allow-inference", action="store_true", required=True)
    args = parser.parse_args()
    networks = ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    if not any(args.bind in ipaddress.IPv4Network(n) for n in networks):
        parser.error("Bind to a private LAN address")
    flags = ["--peer-bind", f"{args.bind}:0"]
    if args.role == "owner":
        if not args.executable or not args.executable.is_absolute():
            parser.error("The owner needs an absolute --executable")
        if not sys.stdout.isatty() and not stat.S_ISFIFO(os.fstat(sys.stdout.fileno()).st_mode):
            parser.error("Send the invitation only to a private terminal or pipe")
        flags.extend(["--provider-network", "--" + args.agent, args.executable.resolve(strict=True)])
    elif args.executable:
        parser.error("The controller does not need a provider")
    with tempfile.TemporaryDirectory(prefix="lil-iroh-") as folder:
        root = Path(folder).resolve()
        password = secrets.token_urlsafe(32).encode()
        with managed["instance"](args.binary.resolve(strict=True), root, password, flags) as (call, _):
            if args.role == "owner":
                host(call, args.agent, root)
            else:
                control(call, args.agent)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    main()
