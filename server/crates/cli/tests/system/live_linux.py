"""Opt-in subscription test with a Linux checkout, a C compiler and two private hosts.

Use --executable for local inference or --managed --linux-executable for a
native Linux turn. SSH or Lima runs the owner's CLI on Linux. Device pairing
replicates the attachment and reply but cannot spend the owner's subscription.
Only a reviewed replacement line can be built. No model text reaches the shell.
"""

from base64 import b64decode, b64encode
from contextlib import contextmanager
import json
from pathlib import Path
import runpy
import secrets
import sys
import tempfile
import time
from types import SimpleNamespace

directory = Path(__file__).resolve().parent
remote = SimpleNamespace(**runpy.run_path(str(directory / "remote_hosts.py")))
hosts = SimpleNamespace(**remote.helpers)
live = SimpleNamespace(**runpy.run_path(str(directory / "live.py")))

# Both the source and the verifier are generated in a fresh directory on Linux.
# The original comparator fails at the integer limits when compiled with -fwrapv.
BROKEN = "int compare(int left, int right) {\n    return left - right;\n}\n"
FIX = "return (left > right) - (left < right);"
CHECK = """#include <limits.h>
#include <stdio.h>
int compare(int, int);
int main(void) {
    if (compare(INT_MIN, INT_MAX) != -1 || compare(INT_MAX, INT_MIN) != 1 ||
        compare(-30, -30) != 0 || compare(-10, 25) != -1) {
        puts("FAILED");
        return 1;
    }
    puts("PASSED");
    return 0;
}
"""
BUILD = b"cc -std=c11 -fwrapv -Wall -Werror compare.c check.c -o check && ./check; exit $?\n"


def worker(binary, address, mode="foreground", *provider):
    if sys.platform != "linux":
        raise RuntimeError("The peer must be a Linux test host")
    flags = []
    if provider:
        consent, agent, executable = provider
        if (mode != "managed" or consent != "--allow-inference"
                or agent not in ("codex", "claude") or not Path(executable).is_absolute()):
            raise RuntimeError("Expected explicit consent and a trusted Linux executable")
        flags = ["--provider-network", "--" + agent, executable]
    with tempfile.TemporaryDirectory(prefix="lil-compare-") as folder:
        root = Path(folder)
        (root / "compare.c").write_text(BROKEN)
        (root / "check.c").write_text(CHECK)
        print(json.dumps(folder), flush=True)
        if mode == "managed":
            runpy.run_path(str(directory / "managed.py"))["worker"](binary, address, flags)
        else:
            hosts.worker(binary, address)


def build(peer, project, *, fixed):
    tid = peer.change("terminal.open", projectId=project)["terminalId"]
    try:
        peer.change("terminal.input", terminalId=tid, dataBase64=b64encode(BUILD).decode())
        result = peer.until("terminal.read", lambda r: not r["terminal"]["running"], terminalId=tid)
        assert not result["truncated"]
        assert result["terminal"]["exitCode"] == (0 if fixed else 1)
        assert (b"PASSED" if fixed else b"FAILED") in b64decode(result["dataBase64"]).splitlines()
    finally:
        peer.change("terminal.close", terminalId=tid)


def replicated(call, method, ready, **params):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        try:
            result = call(method, **params)
            if ready(result):
                return result
        except RuntimeError as exc:
            if str(exc) != method + " returned not_found":
                raise
        time.sleep(0.15)
    raise RuntimeError("No replicated result for " + method)


@contextmanager
def controller(args, path):
    binary = args.binary.resolve(strict=True)
    password = secrets.token_urlsafe(32).encode()
    if args.linux_executable:
        # The controller has no provider or network grant for inference.
        with live.instance(binary, path, password, ["--peer-bind", args.local + ":0"]) as (call, _):
            yield call, None
    else:
        with live.server(binary, args.agent, args.executable.resolve(strict=True), path, password,
                         peer_bind=args.local, managed=args.managed) as session:
            yield session


def verify_linux_owner(local, peer, result):
    thread = result["thread"]
    assert thread["ownerId"] == peer.identity
    assert local("agent.inspect", agent=thread["agent"])["status"] == "notConfigured"
    copy = replicated(local, "thread.read", lambda r: r["items"] == result["items"]
                      and r["turns"] == result["turns"], threadId=thread["threadId"])
    assert copy["thread"]["path"] is None and not copy["pending"]
    # A paired device can see the result, but only the Linux owner's CLI
    # over the private SSH connection can spend this device's subscription.
    try:
        local("remote.turn.start", requestId="denied", ownerId=peer.identity,
              threadId=thread["threadId"], prompt="Return OK. No tools.")
    except RuntimeError as error:
        if str(error) != "remote.turn.start returned forbidden":
            raise
    else:
        raise RuntimeError("Unexpected remote access to a native sign-in")
    print(thread["agent"], "verified Linux inference, replicated answer and denied paired use")


def check(args, peer, path):
    folder = remote.start(peer)
    demo = path / "empty"
    demo.mkdir(mode=0o700)
    with controller(args, path) as (local, event):
        invite = local("device.invite", requestId="invite")
        peer.change("device.join", code=invite["code"])
        project = peer.change("project.register", path=folder, trusted=True)["projectId"]
        target = dict(projectId=project, path="compare.c")
        source = peer.call("file.read", **target)
        assert source["text"] == BROKEN
        build(peer, project, fixed=False)
        print(args.agent, "reproduced a failing C test in the Linux terminal", flush=True)

        encoded = b64encode(source["text"].encode()).decode()
        file = peer.change("attachment.upload", projectId=project, name="compare.c",
                           mediaType="text/plain", dataBase64=encoded)
        attachment = file["attachmentId"]
        replicated(local, "project.list", lambda r: any(p["projectId"] == project for p in r["projects"]))
        replicated(local, "attachment.read", lambda r: r["dataBase64"] == encoded, attachmentId=attachment)
        local("project.bind", projectId=project, path=str(demo), trusted=True, requestId="bind")

        def call(method, **params):
            if args.linux_executable:
                return remote.call(peer, method, params)
            return local(method, **params)

        aid = call("account.save", agent=args.agent, name="Live test", requestId="save")["accountId"]
        call("account.bind", accountId=aid, connected=True, requestId="connect")
        assert call("agent.inspect", agent=args.agent, accountId=aid)["ready"]
        prompt = (
            "The attached C comparator fails at INT_MIN and INT_MAX. Fix it for all signed ints "
            "so it returns exactly -1, 0 or 1. Return only the corrected return statement. "
            "Use two parenthesized comparisons with left first and a space around each operator. "
            "No Markdown, explanation or tools."
        )
        request = dict(projectId=project, agent=args.agent, accountId=aid, access="read",
                       attachmentIds=[attachment], model=args.model, prompt=prompt, requestId="fix")
        receipt = call("thread.start", **request)
        assert call("thread.start", **request) == receipt
        if event is not None:
            live.wait_for_reply(call, event, receipt, FIX)
        result = remote.snapshot(peer, receipt, "completed")
        assert result["thread"]["agent"] == args.agent and result["thread"]["accountId"] == aid
        if args.linux_executable:
            verify_linux_owner(local, peer, result)
        call("account.bind", accountId=aid, connected=False, requestId="disconnect")

    # The controller is offline. Recover the answer from Linux alone.
    peer.call("stop")
    peer.start()
    saved = remote.snapshot(peer, receipt, "completed")
    assert saved["items"] == result["items"] and saved["turns"] == result["turns"]
    assert not saved["pending"]
    if args.linux_executable:
        assert remote.call(peer, "thread.start", request) == receipt
    else:
        assert saved["thread"]["path"] is None
    answer = "".join(i["text"] for i in saved["items"] if i["role"] == "assistant").strip()
    if answer != FIX:
        raise RuntimeError("Refusing to compile an unreviewed response")
    repaired = source["text"].replace("return left - right;", answer)
    save = dict(**target, version=source["version"], text=repaired, requestId="repair")
    version = remote.call(peer, "file.write", save)
    assert remote.call(peer, "file.write", save) == version
    assert peer.call("file.read", **target)["text"] == repaired
    build(peer, project, fixed=True)
    assert not any(demo.iterdir())
    print(args.agent, "live reply reached Linux, survived restart, compiled and passed all C checks")


def main():
    args = hosts.arguments(__doc__, linux_provider=True)
    extra = ["managed"] if args.managed else []
    if args.linux_executable:
        extra.extend(["--allow-inference", args.agent, str(args.linux_executable)])
    _, command = hosts.commands(args, __file__, remote_extra=extra)
    with hosts.Peer(command, args.peer) as peer, tempfile.TemporaryDirectory() as folder:
        check(args, peer, Path(folder).resolve())


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
