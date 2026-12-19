"""Opt-in subscription test with a Linux checkout, a C compiler and two private hosts.

The provider runs on the signed-in host. A test client uses the Linux server's
loopback API through SSH or Lima to control files and the terminal. The servers
replicate attachments and replies over the authenticated device connection.
Only a reviewed replacement line can be built. No model text reaches the shell.
"""

from base64 import b64decode, b64encode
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


def worker(binary, address, mode="foreground"):
    if sys.platform != "linux":
        raise RuntimeError("The peer must be a Linux test host")
    with tempfile.TemporaryDirectory(prefix="lil-compare-") as folder:
        root = Path(folder)
        (root / "compare.c").write_text(BROKEN)
        (root / "check.c").write_text(CHECK)
        print(json.dumps(folder), flush=True)
        if mode == "managed":
            runpy.run_path(str(directory / "managed.py"))["worker"](binary, address)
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


def await_input(call, project, attachment):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        if any(p["projectId"] == project for p in call("project.list")["projects"]):
            try:
                return call("attachment.read", attachmentId=attachment)
            except RuntimeError as exc:
                if str(exc) != "attachment.read returned not_found":
                    raise
        time.sleep(0.15)
    raise RuntimeError("Linux fixture did not reach the signed-in host")


def check(args, peer, path):
    folder = remote.start(peer)
    demo = path / "empty"
    demo.mkdir(mode=0o700)
    password = secrets.token_urlsafe(32).encode()
    with live.server(args.binary.resolve(strict=True), args.agent,
                     args.executable.resolve(strict=True), path, password,
                     peer_bind=args.local, managed=args.managed) as (call, event):
        invite = call("device.invite", requestId="invite")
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
        assert await_input(call, project, attachment)["dataBase64"] == encoded
        call("project.bind", projectId=project, path=str(demo), trusted=True, requestId="bind")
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
        live.wait_for_reply(call, event, receipt, FIX)
        replicated = remote.snapshot(peer, receipt, "completed")
        call("account.bind", accountId=aid, connected=False, requestId="disconnect")

    # The signed-in server is offline. Read the replicated answer on Linux.
    peer.call("stop")
    peer.start()
    saved = remote.snapshot(peer, receipt, "completed")
    assert saved["items"] == replicated["items"] and saved["turns"] == replicated["turns"]
    assert saved["thread"]["path"] is None and not saved["pending"]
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
    args = hosts.arguments(__doc__, provider=True)
    _, command = hosts.commands(args, __file__, remote_extra=["managed"] if args.managed else [])
    with hosts.Peer(command, args.peer) as peer, tempfile.TemporaryDirectory() as folder:
        check(args, peer, Path(folder).resolve())


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
