"""Follow a Lil Code turn and optionally review one-time actions. Python 3.9+."""

import argparse
from contextlib import closing
from getpass import getpass
from http.client import HTTPConnection, HTTPException
import json
import re
import sys
import time
from uuid import uuid4


def connect():
    # Direct loopback connection. Do not forward the token through a proxy.
    return HTTPConnection("127.0.0.1", port, timeout=45)


class Rejected(Exception):
    pass


def call(method, **params):
    # A lost mutation response must be retried with the same request ID.
    body = json.dumps(params).encode()
    for attempt in range(2):
        try:
            with closing(connect()) as http:
                http.request("POST", "/v1/" + method, body, headers)
                reply = http.getresponse()
                data = json.load(reply)
                if reply.status != 200:
                    raise Rejected(data["error"]["code"])
                return data
        except (OSError, HTTPException):
            if attempt:
                raise


def refreshes():
    # Wait for ready before the initial read. On EOF or a lost connection,
    # subscribe again and read the current snapshot. Never replay events.
    while True:
        try:
            with closing(connect()) as http:
                http.request("GET", "/v1/events", headers=headers)
                events = http.getresponse()
                if events.status != 200:
                    raise Rejected("stream access denied")
                event = b""
                for line in events:
                    if line.startswith(b"event:"):
                        event = line.split(b":", 1)[1].strip()
                    elif not line.strip():
                        if event in (b"ready", b"changed"):
                            yield
                        event = b""
        except (OSError, HTTPException):
            pass
        time.sleep(1)


def show(kind, data):
    # JSON escaping keeps control characters in tool output out of the terminal.
    print(json.dumps({"type": kind, "data": data}, ensure_ascii=True), flush=True)


def follow(thread_id, interactive):
    hello = call("server.hello")
    if hello["version"] != 1 or "sse" not in hello["capabilities"]:
        sys.exit("Expected API v1 with SSE")
    grant = call("client.current")
    required = {"read", "approve"} if interactive else {"read"}
    if (
        not grant.get("projectId")
        or grant.get("accountId") is not None
        or grant["clientId"] == "owner"
        or set(grant["scopes"]) != required
    ):
        sys.exit("Use a single-project token with only " + " and ".join(sorted(required)))
    last_seq = None
    for _ in refreshes():
        snapshot = call("thread.read", threadId=thread_id, limit=1)
        thread = snapshot["thread"]
        if thread["projectId"] != grant["projectId"] or thread["threadId"] != thread_id:
            sys.exit("Unexpected project or thread.")
        if interactive and thread["ownerId"] != hello["deviceId"]:
            sys.exit("Review approvals on the device running this turn.")
        if snapshot["seq"] == last_seq:
            continue
        last_seq = snapshot["seq"]
        show("snapshot", snapshot)
        if interactive and snapshot["pending"]:
            pending = snapshot["pending"][0]
            if (
                pending["threadId"] != thread_id
                or pending["turnId"] != thread["turnId"]
                or pending["scope"] != "once"
                or pending["choices"] != ["allowOnce", "deny"]
                or not isinstance(pending["action"], dict)
                or pending["action"].get("kind") not in ("demo", "command", "fileChange")
            ):
                sys.exit("Unknown approval. Nothing was authorized.")
            # Separate the exact request from any instructions in the transcript.
            print(json.dumps(pending, ensure_ascii=True, indent=2), file=sys.stderr)
            answer = input("Review the action above. Type deny or allowOnce: ")
            if answer not in pending["choices"]:
                sys.exit("No decision sent.")
            try:
                call(
                    "approval.respond",
                    requestId=str(uuid4()),
                    threadId=thread_id,
                    turnId=pending["turnId"],
                    approvalId=pending["approvalId"],
                    decision=answer,
                )
            except Rejected as error:
                if str(error) != "stale_approval":
                    raise
                print("Approval expired or already answered.", file=sys.stderr)
        if thread["status"] in ("completed", "failed", "cancelled", "interrupted"):
            try:
                patch = call("changes.diff", threadId=thread_id, turnId=thread["turnId"])
            except Rejected as error:
                if str(error) != "not_found":
                    raise
                patch = None  # Interrupted before capture or still syncing.
            show("review", patch)
            return


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("thread_id")
    parser.add_argument("--interactive", action="store_true", help="prompt for pending decisions")
    args = parser.parse_args()
    if not all(stream.isatty() for stream in (sys.stdin, sys.stdout, sys.stderr)):
        sys.exit("Use a private terminal without pipes or redirection.")
    try:
        value = input("Local server port: ")
        if not re.fullmatch(r"[1-9][0-9]{0,4}", value) or int(value) > 65535:
            sys.exit("Enter a valid local port.")
        port = int(value)
        token = getpass("Project token: ")
        if not re.fullmatch(r"[\w.-]{1,256}", token, re.ASCII):
            sys.exit("Enter a scoped project token.")
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        follow(args.thread_id, args.interactive)
    except (EOFError, KeyboardInterrupt):
        sys.exit("Stopped. Check the thread for pending actions.")
    except Rejected as error:
        sys.exit(str(error))
    except (OSError, HTTPException):
        sys.exit("Connection lost. Check the snapshot before sending another command.")
