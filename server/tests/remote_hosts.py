"""Opt-in paired remote execution check. Run from server/ with Python 3.9+.

Put tests/hosts.py and this file on both machines. The local command
uses SSH for the test helper only. All remote execution goes through the
servers' authenticated device link. No provider, Git fixture or account.
"""

import json
from pathlib import Path
import runpy
import select
import sys
import tempfile
import time

# -I excludes the script directory from imports. Load this checkout's helper.
helpers = runpy.run_path(str(Path(__file__).with_name("hosts.py")))
Peer = helpers["Peer"]
START = "remote.thread.start"
FOLLOW = "remote.turn.start"
STOP = "remote.turn.cancel"
LIST = "remote.approval.list"
ANSWER = "remote.approval.respond"


def worker(binary, address):
    # Keep both temporary directories local to this checkout, including on
    # the guest. The helper tears down its server before removing the profile.
    scratch = Path(__file__).resolve().parents[1] / "target"
    scratch.mkdir(exist_ok=True)
    tempfile.tempdir = str(scratch)
    with tempfile.TemporaryDirectory(prefix="remote-project-") as directory:
        print(json.dumps(directory), flush=True)
        helpers["worker"](binary, address)


def start(peer):
    if not select.select([peer.proc.stdout], [], [], 20)[0]:
        raise RuntimeError("Worker failed to provide a temporary directory")
    folder = json.loads(peer.proc.stdout.readline())
    peer.start()
    methods = {m["name"]: m["grant"] for m in peer.call("api.list")["methods"]}
    for method in (START, FOLLOW, STOP, LIST, ANSWER):
        assert methods.get(method) == "admin", f"Missing admin method {method}"
    return folder


def call(peer, method, params):
    result = peer.call(method, **params)
    assert "error" not in result, (method, result.get("error", {}).get("code"))
    return result


def rejected(peer, method, params, expected):
    result = peer.call(method, **params)
    code = result.get("error", {}).get("code")
    assert code == expected, (method, expected, code)


def snapshot(peer, receipt, status):
    return peer.until(
        "thread.read",
        lambda s: s["thread"]["turnId"] == receipt["turnId"] and s["thread"]["status"] == status,
        threadId=receipt["threadId"],
    )


def live(controller, owner, receipt):
    local = snapshot(owner, receipt, "waiting")
    copy = snapshot(controller, receipt, "waiting")
    assert copy["thread"]["ownerId"] == local["thread"]["ownerId"] == owner.identity
    assert copy["pending"] == [] and copy["thread"]["path"] is None
    query = dict(threadId=receipt["threadId"], ownerId=owner.identity)
    reply = call(controller, LIST, query)
    assert reply["ownerId"] == owner.identity
    assert reply["pending"] == local["pending"] and len(reply["pending"]) == 1
    action = reply["pending"][0]
    assert action["turnId"] == receipt["turnId"] and action["threadId"] == receipt["threadId"]
    assert action["scope"] == "once" and action["action"]["kind"] == "demo"
    assert action["cwd"] == local["thread"]["path"]
    assert action["expiresAt"] > time.time() * 1000
    return action


def finish_while_disconnected(controller, owner, create):
    request = dict(create, requestId="while-away", prompt="wait")
    receipt = call(controller, START, request)
    tid = receipt["threadId"]
    partial = controller.until(
        "thread.read",
        lambda s: [item["text"] for item in s["items"]] == ["wait", "waiting"],
        threadId=tid,
    )
    assert partial["thread"]["status"] == "running"
    controller.call("stop")

    # The owner can keep working without the controller. Finish before the
    # controller returns so it cannot have seen a live completion event.
    owner.change("turn.steer", threadId=tid, turnId=receipt["turnId"], prompt="finish")
    done = snapshot(owner, receipt, "completed")
    assert [item["text"] for item in done["items"]] == ["wait", "waiting", "finish", "finish"]

    controller.start()
    assert call(controller, START, request) == receipt
    copied = controller.until(
        "thread.read",
        lambda s: s["turns"] == done["turns"] and s["items"] == done["items"],
        threadId=tid,
    )
    assert copied["thread"]["status"] == "completed" and copied["thread"]["path"] is None
    assert len(copied["turns"]) == 1
    assert len(owner.call("thread.list")["threads"]) == 2


def scenario(controller, owner, decision):
    folder = start(owner)
    start(controller)
    assert owner.identity != controller.identity
    project = call(owner, "project.register", dict(requestId="create", path=folder, trusted=True))
    controller.change("device.join", code=owner.change("device.invite")["code"])
    remote = controller.until("project.list", lambda p: p["projects"])["projects"][0]
    assert remote["projectId"] == project["projectId"]
    assert remote["path"] is None and remote["trusted"] is False

    # Same ID as the owner's local register call. Receipts are scoped by sender.
    create = dict(ownerId=owner.identity, requestId="create", projectId=project["projectId"],
                  agent="fake", access="read", prompt="ask")
    first = call(controller, START, create)
    assert first == call(controller, START, create)
    rejected(controller, START, dict(create, prompt="different"), "request_conflict")
    query = dict(ownerId=owner.identity, threadId=first["threadId"])
    action = live(controller, owner, first)
    answer = dict(query, requestId="answer", turnId=first["turnId"],
                  approvalId=action["approvalId"], decision=decision)
    ack = call(controller, ANSWER, answer)
    assert ack["ok"] and call(controller, ANSWER, answer) == ack
    done = snapshot(owner, first, "completed")
    assert done["thread"]["path"] == folder
    expected = "approved" if decision == "allowOnce" else "denied"
    assert [item["text"] for item in done["items"] if item["role"] == "tool"] == [expected]
    rejected(controller, ANSWER, dict(answer, requestId="consumed"), "stale_approval")

    follow = dict(query, requestId="follow", prompt="ask")
    second = call(controller, FOLLOW, follow)
    assert second["threadId"] == first["threadId"] and second["turnId"] != first["turnId"]
    approval = live(controller, owner, second)
    stop = dict(query, requestId="cancel", turnId=second["turnId"])
    rejected(controller, STOP, dict(stop, requestId="old", turnId=first["turnId"]), "stale_turn")
    assert call(controller, STOP, stop)["ok"]
    cancelled = snapshot(owner, second, "cancelled")
    assert len(cancelled["turns"]) == 2
    late = dict(answer, requestId="cancelled", turnId=second["turnId"],
                approvalId=approval["approvalId"])
    rejected(controller, ANSWER, late, "stale_approval")
    replica = snapshot(controller, second, "cancelled")
    assert replica["turns"] == cancelled["turns"] and replica["items"] == cancelled["items"]

    # Neither server can answer these retries from in-memory state.
    controller.call("stop")
    owner.call("stop")
    owner.start()
    controller.start()
    for method, request, result in (
        (START, create, first), (FOLLOW, follow, second), (ANSWER, answer, ack), (STOP, stop, {"ok": True})
    ):
        assert call(controller, method, request) == result
    assert len(owner.call("thread.list")["threads"]) == 1
    assert len(snapshot(owner, second, "cancelled")["turns"]) == 2
    assert call(controller, LIST, query)["pending"] == []

    finish_while_disconnected(controller, owner, create)

    third = call(controller, FOLLOW, dict(follow, requestId="interrupt"))
    pending = live(controller, owner, third)
    interrupted = dict(answer, requestId="offline-decision", turnId=third["turnId"],
                       approvalId=pending["approvalId"])
    offline = dict(follow, requestId="offline-turn")
    owner.call("stop")
    for method, params in ((LIST, query), (ANSWER, interrupted), (FOLLOW, offline)):
        rejected(controller, method, params, "owner_unavailable")
    owner.start()
    snapshot(controller, third, "interrupted")
    assert call(controller, LIST, query)["pending"] == []
    rejected(controller, ANSWER, interrupted, "stale_approval")
    assert len(snapshot(owner, third, "interrupted")["turns"]) == 3

    # Only an explicit retry can create the offline turn. Revoke its controller
    # while the request for approval is live on the execution owner.
    fourth = call(controller, FOLLOW, offline)
    assert fourth == call(controller, FOLLOW, offline)
    pending = live(controller, owner, fourth)
    owner.change("device.revoke", deviceId=controller.identity)
    revoked = dict(answer, requestId="revoked", turnId=fourth["turnId"],
                   approvalId=pending["approvalId"], decision="allowOnce")
    for method, params in ((START, create), (LIST, query), (ANSWER, revoked),
                           (STOP, dict(stop, requestId="revoked-stop", turnId=fourth["turnId"]))):
        rejected(controller, method, params, "forbidden")
    unchanged = snapshot(owner, fourth, "waiting")
    assert unchanged["pending"] == [pending] and len(unchanged["turns"]) == 4
    owner.change("turn.cancel", threadId=fourth["threadId"], turnId=fourth["turnId"])
    snapshot(owner, fourth, "cancelled")


def main():
    args = helpers["arguments"](__doc__)
    local, remote = helpers["commands"](args, __file__)
    for direction, decision in (("local to peer", "allowOnce"), ("peer to local", "deny")):
        with Peer(local, args.local) as here, Peer(remote, args.peer) as there:
            controller, owner = (here, there) if direction == "local to peer" else (there, here)
            scenario(controller, owner, decision)
        print(f"{direction} passed: {decision}, cancel, durable retries, offline progress, restart recovery, stale decisions, revocation",
              flush=True)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
