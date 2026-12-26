"""Opt-in live turn with two private hosts and disposable profiles.

Only the local machine needs a provider. SSH or Lima sets up the peer.
The paired peer sends the turn over Iroh using a generated attachment.
"""

from base64 import b64encode
from pathlib import Path
import runpy
import secrets
import tempfile
from types import SimpleNamespace

directory = Path(__file__).resolve().parent
hosts = SimpleNamespace(**runpy.run_path(str(directory / "hosts.py")))
live = SimpleNamespace(**runpy.run_path(str(directory / "live.py")))


def check(args, replica):
    replica.start()
    marker = "OK_" + secrets.token_hex(5)
    encoded = b64encode(marker.encode()).decode("ascii")
    secret = secrets.token_urlsafe(32).encode()
    with tempfile.TemporaryDirectory(prefix="paired-test-") as folder:
        path = Path(folder).resolve()
        demo = path / "demo"
        demo.mkdir(mode=0o700)
        with live.server(args.binary.resolve(strict=True), args.agent,
                         args.executable.resolve(strict=True), path, secret,
                         peer_bind=args.local, managed=args.managed) as (call, event):
            owner = call("device.list")["deviceId"]
            invite = call("device.invite", requestId="invite")
            replica.change("device.join", code=invite["code"])
            project = call("project.register", requestId="project", path=str(demo), trusted=True)
            account = call("account.save", requestId="save", name="Test login", agent=args.agent,
                           auth="subscription")
            aid = account["accountId"]
            binding = call("account.bind", requestId="bind", accountId=aid, connected=True)
            assert binding["credentialStatus"] == "localLogin"
            info = call("agent.inspect", accountId=aid, agent=args.agent)
            if not info["ready"]:
                raise RuntimeError("Native provider unavailable")
            remote = replica.until("account.list", lambda result: any(
                item["accountId"] == aid for item in result["accounts"]))
            assert len(remote["accounts"]) == 1
            assert remote["accounts"][0]["credentialStatus"] == "reauthenticationRequired"
            file = call("attachment.upload", requestId="upload", projectId=project["projectId"],
                        name="sample.txt", mediaType="text/plain", dataBase64=encoded)
            data = dict(requestId="start", projectId=project["projectId"], access="read",
                        accountId=aid, model=args.model, attachmentIds=[file["attachmentId"]],
                        prompt="Reply with the exact contents of sample.txt. No tools or other text.")
            receipt = replica.call("remote.thread.start", ownerId=owner, **data)
            assert "threadId" in receipt, receipt.get("error", {}).get("code")
            assert receipt == replica.call("remote.thread.start", ownerId=owner, **data)
            live.wait_for_reply(call, event, receipt, marker)
            tid = receipt["threadId"]
            complete = call("thread.read", threadId=tid)
            copy = replica.until("thread.read", lambda t: t["entries"] == complete["entries"]
                                 and t["turns"] == complete["turns"], threadId=tid)
            assert copy["thread"]["ownerId"] == owner
            assert copy["thread"]["agent"] == args.agent and copy["thread"]["accountId"] == aid
            assert copy["thread"]["access"] == copy["turns"][-1]["access"] == "read"
            assert copy["thread"]["path"] is None and not copy["pending"]
            mirrored = replica.until("attachment.read", lambda value: value["dataBase64"] == encoded,
                                     attachmentId=file["attachmentId"])
            assert mirrored["attachment"] == file
            # Disconnecting the execution host's own login must take effect
            # before another paired turn can start.
            call("account.bind", requestId="detach", accountId=aid, connected=False)
            denied = replica.call("remote.turn.start", ownerId=owner, threadId=tid,
                                  requestId="denied", prompt="Reply with OK. No tools.")
            assert denied.get("error", {}).get("code") == "reauth_required"
            assert len(call("thread.read", threadId=tid)["turns"]) == 1
        # The owner is off. Restarting the replica must still load history and
        # its attachment from its own encrypted profile.
        replica.call("stop")
        replica.start()
        saved = replica.call("thread.read", threadId=tid)
        assert saved["entries"] == complete["entries"] and saved["turns"] == complete["turns"]
        assert replica.call("attachment.read", attachmentId=file["attachmentId"]) == mirrored
        assert not any((path / "profile").rglob("auth.json"))
        print(args.agent, "paired start, attachment, history, disconnect and offline restart passed")


def main():
    args = hosts.arguments(__doc__, provider=True)
    peer_script = "managed.py" if args.managed else "hosts.py"
    _, peer = hosts.commands(args, str(directory / peer_script))
    with hosts.Peer(peer, args.peer) as replica:
        check(args, replica)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    main()
