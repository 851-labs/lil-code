"""Exercise project approvals over Iroh using only a compiled test provider.

Start the Linux owner, then give its invitation privately to a controller
on another host. Use two private IPv4 addresses. No provider login is used.
"""

import argparse
from contextlib import closing, contextmanager
from getpass import getpass
import http.client
import ipaddress
import json
import os
from pathlib import Path
import runpy
import secrets
import select
import stat
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
lab = runpy.run_path(str(HERE / "live_iroh.py"))
wait_for = lab["wait_for"]
instance = lab["managed"]["instance"]


def setup(root, agent):
    provider = root / "provider"
    subprocess.run(["rustc", "--edition=2024", HERE.parent / "fixtures/subscription.rs",
                    "-o", provider], check=True)
    provider.chmod(0o700)
    home = root / "home"
    login = home / (".codex/auth.json" if agent == "codex"
                    else ".local/share/miso/claude/.credentials.json")
    login.parent.mkdir(parents=True)
    login.write_bytes(b"{}")
    project = root / "demo"
    project.mkdir()
    (project / "demo.txt").write_text("initial\n")
    (project / "demo.test.mjs").write_bytes((HERE.parent / "fixtures/demo.test.mjs").read_bytes())
    for args in (["init", "-q", "--template=", "--initial-branch=main"],
                 ["add", "demo.txt", "demo.test.mjs"], ["commit", "-qm", "base"]):
        subprocess.run(["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "-c",
                        "user.name=Fixture", "-c", "user.email=test@example.invalid", *args],
                       cwd=project, check=True,
                       env={"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null"})
    return provider, home, project


@contextmanager
def foreground(binary, root, home, flags):
    # Managed instances intentionally discard HOME. Use the foreground CLI
    # so even the native account probes see only the synthetic login above.
    cmd = [binary, "serve", "--profile", root / "profile", "--port", "0",
           "--passphrase-stdin", "--print-token", *flags]
    with subprocess.Popen(cmd, env={"HOME": str(home)}, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, cwd=root) as child:
        try:
            child.stdin.write(secrets.token_urlsafe(32).encode() + b"\n")
            child.stdin.close()
            if not select.select([child.stdout], [], [], 30)[0]:
                raise RuntimeError("Owner did not start")
            ready = json.loads(child.stdout.readline())
            url = urlsplit(ready["url"])
            assert url.hostname == "127.0.0.1"
            headers = {"Authorization": "Bearer " + ready["token"],
                       "Content-Type": "application/json"}

            def call(method, **params):
                with closing(http.client.HTTPConnection(url.hostname, url.port, timeout=30)) as httpc:
                    httpc.request("POST", "/v1/" + method, json.dumps(params).encode(), headers)
                    res = httpc.getresponse()
                    data = json.load(res)
                    if res.status != 200:
                        raise lab["Rejected"](method, data["error"]["code"])
                    return data

            yield call
        finally:
            child.terminate()
            try:
                child.wait(40)
            except subprocess.TimeoutExpired:
                child.kill()
                raise


def host(call, project, agent):
    assert "conversationAccess" in call("server.hello")["capabilities"]
    call("project.register", requestId="project", path=str(project), trusted=True)
    account = call("account.save", requestId="account", name="Fixture", agent=agent,
                   auth="subscription")["accountId"]
    bound = call("account.bind", requestId="connect", accountId=account, connected=True)
    assert bound["credentialStatus"] == "localLogin"
    print(call("device.invite", requestId="invite")["code"], flush=True)

    wait_for(call, "project.list", lambda v: v["projects"][0]["name"] == "verified", timeout=180)
    thread, = call("thread.list")["threads"]
    view = call("thread.read", threadId=thread["threadId"])
    assert view["thread"]["accountId"] == account and view["thread"]["agent"] == agent
    assert [t["access"] for t in view["turns"]] == ["edit", "read", "none", "edit", "edit"]
    assert [t["status"] for t in view["turns"]] == ["completed"] * 3 + ["cancelled", "waiting"]
    waiting, = view["pending"]
    assert waiting["action"] == dict(kind="fileChange", cwd=waiting["cwd"], changes=[
        dict(type="diff", path="pending.txt", oldText=None, newText="unwanted")])
    tree = Path(view["thread"]["path"])
    assert (project / "demo.txt").read_text() == "initial\n"
    assert (tree / "demo.txt").read_text() == "fixed\n"
    assert not (tree / "denied.txt").exists() and not (tree / "pending.txt").exists()
    group = call("device.list")
    peer, = (d["deviceId"] for d in group["devices"] if d["deviceId"] != group["deviceId"])
    call("device.revoke", requestId="revoke", deviceId=peer)
    stopped = wait_for(call, "thread.read", lambda v: v["turns"][-1]["status"] == "interrupted",
                       threadId=thread["threadId"], timeout=15)
    assert not stopped["pending"] and not (tree / "pending.txt").exists()
    try:
        call("approval.respond", requestId="stale", threadId=thread["threadId"],
             turnId=waiting["turnId"], approvalId=waiting["approvalId"], decision="allowOnce")
    except lab["Rejected"] as error:
        assert error.code == "stale_approval"
    else:
        raise RuntimeError("The owner accepted a revoked approval")
    print(agent, "owner verified worktree, unchanged original and withdrawn approval", file=sys.stderr)
    # Keep the transport alive until the controller can observe the revocation.
    time.sleep(4)


def finished(call, receipt, status="completed"):
    def ready(view):
        turn = view["turns"][-1]
        return (turn["turnId"] == receipt["turnId"]
                and turn["status"] not in ("running", "waiting", "stopping"))

    view = wait_for(call, "thread.read", ready, threadId=receipt["threadId"])
    assert view["turns"][-1]["status"] == status and view["thread"]["path"] is None
    return "".join(i.get("text") or i.get("output") or "" for i in view["entries"] if i["turnId"] == receipt["turnId"])


def control(call, agent):
    code = getpass("Private invitation: ") if sys.stdin.isatty() else sys.stdin.readline().strip()
    call("device.join", requestId="join", code=code)
    group = call("device.list")
    owner = group["founderId"]
    assert group["deviceId"] != owner and len(group["devices"]) == 2
    project, = wait_for(call, "project.list", lambda v: v["projects"])["projects"]
    account, = wait_for(call, "account.list", lambda v: v["accounts"])["accounts"]
    assert account["auth"] == "subscription" and account["agent"] == agent
    assert account["credentialStatus"] == "reauthenticationRequired"
    assert project["path"] is None and not project["trusted"]
    request = dict(ownerId=owner, projectId=project["projectId"], accountId=account["accountId"],
                   prompt="make change", requestId="start",
                   access="edit", location={"kind": "newWorktree", "base": "HEAD"})
    first = call("remote.thread.start", **request)
    assert call("remote.thread.start", **request) == first
    target = dict(ownerId=owner, threadId=first["threadId"])
    seen = set()

    def pending(receipt):
        def fresh(result):
            return any(a["approvalId"] not in seen for a in result["pending"])

        action, = wait_for(call, "remote.approval.list", fresh, timeout=35, **target)["pending"]
        assert action["turnId"] == receipt["turnId"] and action["scope"] == "once"
        assert action["threadId"] == target["threadId"] and action["agent"] == agent
        seen.add(action["approvalId"])
        return action

    # Approve only the precise fixture actions. Unexpected previews fail closed.
    for step, decision in enumerate(("deny", "allowOnce", "allowOnce")):
        approval = pending(first)
        action = approval["action"]
        if step < 2:
            expected = (("denied.txt", None, "do not save"), ("demo.txt", "initial\n", "fixed\n"))
            name, before, after = expected[step]
            assert action == dict(kind="fileChange", cwd=approval["cwd"], changes=[
                dict(type="diff", path=name, oldText=before, newText=after)])
        else:
            script = "node --test demo.test.mjs"
            assert action == dict(kind="command", cwd=approval["cwd"], command=script,
                                  isolatedCopy=True, network=False)
        answer = dict(target, approvalId=approval["approvalId"], turnId=first["turnId"],
                      requestId=f"answer-{step}", decision=decision)
        assert call("remote.approval.respond", **answer)["ok"]
        assert call("remote.approval.respond", **answer)["ok"]
    output = finished(call, first)
    assert "FIXTURE_DONE" in output and "the approved change is visible" in output
    patch = wait_for(call, "changes.diff", lambda v: v["available"], **first)
    change, = patch["files"]
    assert "+fixed" in change["patch"]
    read = dict(target, requestId="again", prompt="follow up read-only",
                expectedHeadTurnId=first["turnId"], access="read")
    follow = call("remote.turn.start", **read)
    assert "FOLLOW_OK" in finished(call, follow)
    assert call("remote.turn.start", **read) == follow
    for request_id, code in (("again", "request_conflict"), ("stale", "stale_turn")):
        try:
            call("remote.turn.start", **dict(read, requestId=request_id, access="edit"))
        except lab["Rejected"] as error:
            assert error.code == code
        else:
            raise AssertionError("A stale or changed request restored write access")
    chat = call("remote.turn.start", **target, requestId="chat", prompt="text only",
                expectedHeadTurnId=follow["turnId"], access="none")
    assert "TEXT_ONLY_OK" in finished(call, chat)
    view = call("thread.read", threadId=chat["threadId"])
    assert view["thread"]["access"] == "none" and view["thread"]["path"] is None
    assert all(i["kind"] != "tool" for i in view["entries"] if i["turnId"] == chat["turnId"])
    last = call("remote.turn.start", **target, requestId="wait", prompt="pending",
                expectedHeadTurnId=chat["turnId"], access="edit")
    pending(last)
    assert call("remote.turn.cancel", **target, requestId="cancel", turnId=last["turnId"])["ok"]
    finished(call, last, "cancelled")
    revoked = call("remote.turn.start", **target, requestId="withdraw", prompt="pending")
    pending(revoked)
    call("project.update", requestId="done", projectId=project["projectId"], name="verified")
    # Let the update replicate before exiting. Only replay the original receipt.
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        try:
            assert call("remote.thread.start", **request) == first
        except lab["Rejected"] as error:
            if error.code != "forbidden":
                raise
            print(agent, "Iroh edit, test, patch, read, no access, stale requests, cancel and revoke passed")
            return
        time.sleep(0.25)
    raise RuntimeError("Owner did not confirm completion")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=("owner", "controller"))
    parser.add_argument("--bind", type=ipaddress.IPv4Address, required=True)
    parser.add_argument("--agent", required=True, choices=("codex", "claude"))
    parser.add_argument("--binary", type=Path, default=Path("target/debug/miso"))
    args = parser.parse_args()
    networks = ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    if not any(args.bind in ipaddress.IPv4Network(s) for s in networks):
        parser.error("Use a private address")
    flags = ["--peer-bind", f"{args.bind}:0"]
    binary = args.binary.resolve(strict=True)
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="miso-test-") as tmp:
        root = Path(tmp).resolve()
        if args.role == "owner":
            if args.agent == "claude" and sys.platform != "linux":
                parser.error("A fixture cannot use the native macOS Keychain launch path")
            if not sys.stdout.isatty() and not stat.S_ISFIFO(os.fstat(sys.stdout.fileno()).st_mode):
                parser.error("Give the invitation privately through a terminal or pipe")
            provider, home, project = setup(root, args.agent)
            flags.extend(["--provider-network", "--" + args.agent, provider])
            with foreground(binary, root, home, flags) as call:
                host(call, project, args.agent)
        else:
            with instance(binary, root, secrets.token_urlsafe(32).encode(), flags) as (call, _):
                control(call, args.agent)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    main()
