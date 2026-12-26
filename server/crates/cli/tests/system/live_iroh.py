"""Run on each host separately. Only the owner needs a signed-in provider.

Give the owner's single-use invitation privately to the controller on stdin.
The controller has no provider, checkout or shell connection to the owner.
Both sides create and remove their own temporary managed service.
Use --project on both sides to approve one edit and one offline Node test.
Use --authorize on both sides to sign in from the controller's browser.
This writes a native sign-in on Linux. Use a disposable OS user only.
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
projects = runpy.run_path(str(Path(__file__).with_name("live_projects.py")))
ORIGINAL = "initial\n"


def wait_for(call, method, ready, *, timeout=100, **params):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            value = call(method, **params)
        except Rejected as error:
            # A receipt can arrive before the first copy of the thread.
            if method != "thread.read" or error.code != "not_found":
                raise
        else:
            if ready(value):
                return value
        time.sleep(0.25)
    raise projects["Failure"]("Timed out waiting for " + method)


def host(call, agent, root, coding, authorize=False):
    folder = root / "demo"
    assert "conversationAccess" in call("server.hello")["capabilities"]
    if coding:
        projects["repository"](folder, ORIGINAL)
    else:
        folder.mkdir(mode=0o700)
    call("project.register", requestId="register", path=str(folder), trusted=True,
         name="Project QA" if coding else "Chat QA")
    if authorize:
        assert not call("account.list")["accounts"]
        print(call("device.invite", requestId="invite")["code"], flush=True)

        def connected(view):
            if call("project.list")["projects"][0]["name"] == "failed":
                raise projects["Failure"]("Controller sign-in check failed")
            return any(a["agent"] == agent and a["credentialStatus"] == "localLogin"
                       for a in view["accounts"])

        ready = wait_for(call, "account.list", connected, timeout=420)
        account, = ready["accounts"]
        aid = account["accountId"]
    else:
        account = call("account.save", requestId="save", agent=agent, name="Iroh test", auth="subscription")
        aid = account["accountId"]
        bound = call("account.bind", requestId="bind", accountId=aid, connected=True)
        assert bound["credentialStatus"] == "localLogin"
    if not call("agent.inspect", agent=agent, accountId=aid)["ready"]:
        raise projects["Failure"]("Sign in on the execution host first")
    if not authorize:
        print(call("device.invite", requestId="invite")["code"], flush=True)

    # Keep serving until the controller has actually received the last turn.
    result = wait_for(call, "project.list", lambda v: v["projects"][0]["name"] in ("verified", "failed"),
                      timeout=600)
    group = call("device.list")
    peer, = (d["deviceId"] for d in group["devices"] if d["deviceId"] != group["deviceId"])
    call("device.revoke", requestId="revoke", deviceId=peer)
    assert result["projects"][0]["name"] == "verified"
    # A removed peer cannot send another acknowledgement. Keep the endpoint
    # available briefly so the controller can verify an explicit refusal.
    time.sleep(5)
    thread, = call("thread.list")["threads"]
    assert thread["ownerId"] == group["deviceId"]
    assert thread["accountId"] == aid and thread["agent"] == agent
    result = call("thread.read", threadId=thread["threadId"])
    if coding:
        check_worktree(call, folder, thread, result)
        print(agent, "owner verified test results, worktree, original and saved patch", file=sys.stderr)
    else:
        assert thread["access"] == "none" and thread["path"] is None
        assert all(turn["access"] == "none" for turn in result["turns"])
        assert [t["status"] for t in result["turns"]] == ["completed", "completed", "cancelled"]
        print(agent, "verified one thread and three turns on the execution host", file=sys.stderr)
    call("account.bind", requestId="detach", accountId=aid, connected=False)


def verify_turn(call, receipt, owner, expected):
    def finished(view):
        turn = view["turns"][-1]
        return turn["turnId"] == receipt["turnId"] and turn["status"] not in ("running", "stopping")

    view = wait_for(call, "thread.read", finished, threadId=receipt["threadId"])
    assert view["thread"]["ownerId"] == owner and view["thread"]["path"] is None
    assert view["thread"]["access"] == view["turns"][-1]["access"] == "none"
    assert not view["pending"] and all(item["kind"] != "tool" for item in view["entries"])
    turn = view["turns"][-1]
    assert turn["status"] == ("cancelled" if expected is None else "completed"), turn["error"]
    if expected is not None:
        reply = "".join(i["text"] for i in view["entries"]
                        if i["turnId"] == receipt["turnId"] and i.get("role") == "assistant")
        assert reply.strip() == expected


def check_worktree(call, folder, thread, view):
    worktree = Path(view["thread"]["path"])
    assert worktree != folder and thread["location"]["kind"] == "newWorktree"
    assert thread["access"] == "edit" and not view["pending"]
    assert [t["status"] for t in view["turns"]] == ["completed"]
    git = projects["git"]
    assert git(folder, "rev-parse", "HEAD") == git(worktree, "rev-parse", "HEAD")
    assert git(folder, "status", "--porcelain") == b""
    assert (folder / "demo.txt").read_bytes() == ORIGINAL.encode()
    assert git(worktree, "status", "--porcelain") == b" M demo.txt\n"
    assert (worktree / "demo.txt").read_bytes() == b"fixed\n"
    patch = call("changes.diff", threadId=thread["threadId"], turnId=thread["turnId"])
    projects["check_review"](view, patch, ORIGINAL)


def project_turn(call, base, agent):
    request = dict(base, access="edit", prompt=projects["PROMPT"],
                   location={"kind": "newWorktree", "base": "HEAD"})
    first = call("remote.thread.start", **request)
    target = dict(ownerId=request["ownerId"], threadId=first["threadId"])
    seen = set()
    steps = ("edit", "test")
    folder = None

    def finished(view):
        nonlocal folder
        thread = view["thread"]
        assert thread["path"] is None and thread["agent"] == agent
        assert all(thread[key] == request[key] for key in
                   ("accountId", "projectId", "ownerId", "access", "location"))
        turn, = view["turns"]
        assert turn["turnId"] == first["turnId"] and turn["access"] == "edit"
        if turn["status"] != "waiting":
            return turn["status"] not in ("running", "stopping")

        # Fetch the live preview from the owner. Never approve from history.
        pending = call("remote.approval.list", **target)["pending"]
        if not pending:
            return False
        approval, = pending
        if approval["approvalId"] in seen:
            return False
        assert len(seen) < len(steps)
        step = steps[len(seen)]
        if folder is None:
            folder = approval["cwd"]
            assert Path(folder).is_absolute()
        projects["check_preview"](approval, first, agent, folder, ORIGINAL, step)
        answer = dict(first, ownerId=target["ownerId"], approvalId=approval["approvalId"],
                      requestId=request["requestId"] + "-" + step, decision="allowOnce")
        result = call("remote.approval.respond", **answer)
        assert result["ok"] and call("remote.approval.respond", **answer) == result
        seen.add(approval["approvalId"])
        print(agent, step, "approved once over Iroh", flush=True)
        return False

    try:
        assert call("remote.thread.start", **request) == first
        print(agent, "paired project start and duplicate receipt passed", flush=True)
        view = wait_for(call, "thread.read", finished, timeout=180, threadId=first["threadId"])
    except Exception:
        call("remote.turn.cancel", ownerId=target["ownerId"], **first,
             requestId=request["requestId"] + "-cancel")
        raise
    projects["check_completed"](view["turns"][-1])
    assert len(seen) == len(steps) and not view["pending"]
    patch = wait_for(call, "changes.diff", lambda v: v["available"], **first)
    projects["check_review"](view, patch, ORIGINAL)
    print(agent, "replicated test results and saved patch passed", flush=True)
    return request, first


def authorize_linux(call, owner, agent):
    assert "remoteLogin" in call("server.hello")["capabilities"]
    profile = call("account.save", requestId="save", agent=agent, name="Iroh test", auth="subscription")
    aid = profile["accountId"]
    start = dict(requestId="preflight", ownerId=owner, accountId=aid)
    receipt = call("remote.login.start", **start)
    assert set(receipt) == {"loginId"} and call("remote.login.start", **start) == receipt
    state = wait_for(call, "remote.login.read", lambda s: s["state"] != "starting", **receipt)
    assert state["state"] == "waiting" and state["launchUrl"].startswith("http://127.0.0.1:")
    stop = dict(requestId="cancel-login", **receipt)
    assert call("remote.login.cancel", **stop) == call("remote.login.cancel", **stop) == {"ok": True}
    state = wait_for(call, "remote.login.read", lambda s: s["state"] != "waiting", **receipt)
    assert state["state"] == "cancelled" and "launchUrl" not in state
    print(agent, "approve the official Linux CLI in this browser", flush=True)
    call.login(owner, aid)
    retry = call("remote.login.start", requestId="occupied", ownerId=owner, accountId=aid)
    state = wait_for(call, "remote.login.read", lambda s: s["state"] != "starting", **retry)
    assert state.get("error") == "login_in_use" and "launchUrl" not in state
    assert call("account.list")["accounts"] == [profile]
    print(agent, "Linux sign-in confirmed, existing login protected", flush=True)


def control(call, agent, coding, authorize=False):
    assert call("agent.inspect", agent=agent)["status"] == "notConfigured"
    code = getpass("Private invitation: ") if sys.stdin.isatty() else sys.stdin.readline().strip()
    if authorize:
        call.join(code)
    else:
        call("device.join", requestId="join", code=code)
    group = call("device.list")
    owner = group["founderId"]
    assert owner != group["deviceId"] and len(group["devices"]) == 2
    project, = wait_for(call, "project.list", lambda v: v["projects"])["projects"]
    assert project["path"] is None and not project["trusted"]
    try:
        if authorize:
            authorize_linux(call, owner, agent)
        account, = wait_for(call, "account.list", lambda v: v["accounts"])["accounts"]
        assert account["auth"] == "subscription" and account["agent"] == agent
        assert account["credentialStatus"] == "reauthenticationRequired"
        base = dict(requestId="start", ownerId=owner, projectId=project["projectId"],
                    accountId=account["accountId"])
        assert project["name"] == ("Project QA" if coding else "Chat QA")
        turn = project_turn if coding else chat_turns
        request, first = turn(call, base, agent)
    except Exception:
        call("project.update", requestId="failed", projectId=project["projectId"], name="failed")
        raise
    call("project.update", requestId="done", projectId=project["projectId"], name="verified")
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


def chat_turns(call, base, agent):
    owner = base["ownerId"]
    marker = "OK_" + secrets.token_hex(5)
    request = dict(base, access="none", prompt=f"Reply with exactly {marker}. No other text or tools.")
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
    print(agent, "follow-up with context, cancellation and replication passed", flush=True)
    return request, first


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=("owner", "controller"))
    parser.add_argument("--agent", required=True, choices=("codex", "claude"))
    parser.add_argument("--bind", type=ipaddress.IPv4Address, required=True)
    parser.add_argument("--executable", type=Path, help="Trusted provider binary on the owner only")
    parser.add_argument("--binary", type=Path, default=Path("target/debug/miso"))
    parser.add_argument("--project", action="store_true", help="Use a disposable trusted Git project")
    parser.add_argument("--authorize", action="store_true",
                        help="Authorize a fresh Linux user from this test controller's browser")
    parser.add_argument("--allow-inference", action="store_true", required=True)
    args = parser.parse_args()
    networks = ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")
    if not any(args.bind in ipaddress.IPv4Network(n) for n in networks):
        parser.error("Bind to a private LAN address")
    flags = ["--peer-bind", f"{args.bind}:0"]
    if args.role == "owner":
        if args.authorize:
            if sys.platform != "linux":
                parser.error("Remote authorization currently requires a Linux execution owner")
            location = (".codex/auth.json" if args.agent == "codex"
                        else ".local/share/miso/claude/.credentials.json")
            if os.path.lexists(Path.home() / location):
                parser.error("Use a disposable Linux user without a native login")
        if not args.executable or not args.executable.is_absolute():
            parser.error("The owner needs an absolute --executable")
        if not sys.stdout.isatty() and not stat.S_ISFIFO(os.fstat(sys.stdout.fileno()).st_mode):
            parser.error("Send the invitation only to a private terminal or pipe")
        flags.extend(["--provider-network", "--" + args.agent, args.executable.resolve(strict=True)])
    elif args.executable:
        parser.error("The controller does not need a provider")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="miso-iroh-") as folder:
        root = Path(folder).resolve()
        password = secrets.token_urlsafe(32).encode()
        with managed["instance"](args.binary.resolve(strict=True), root, password, flags) as (call, _):
            if args.role == "owner":
                host(call, args.agent, root, args.project, args.authorize)
            else:
                control(call, args.agent, args.project, args.authorize)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    try:
        main()
    except Exception as error:
        # Never emit the invitation, provider output or local paths on failure.
        if isinstance(error, Rejected):
            print("API rejection", error.code, file=sys.stderr)
        elif isinstance(error, projects["Failure"]):
            print(str(error), file=sys.stderr)
        else:
            trace = error.__traceback__
            while trace.tb_next:
                trace = trace.tb_next
            print(type(error).__name__, "at", trace.tb_lineno, file=sys.stderr)
        raise SystemExit(1) from None
