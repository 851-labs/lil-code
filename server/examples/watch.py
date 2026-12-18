"""Follow one Lil Code thread over HTTP. Requires Python 3.9+ and no packages."""

import argparse
from contextlib import closing
from http.client import HTTPConnection, HTTPException
import json
import os
import sys
import time
from urllib.parse import urlsplit
from uuid import uuid4


def connect():
    # Direct loopback connection. Do not forward the token through a proxy.
    return HTTPConnection("127.0.0.1", url.port, timeout=45)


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
    if call("server.hello")["version"] != 1:
        sys.exit("Unsupported protocol version")
    last_seq = None
    for _ in refreshes():
        snapshot = call("thread.read", threadId=thread_id, limit=1)
        if snapshot["seq"] == last_seq:
            continue
        last_seq = snapshot["seq"]
        show("snapshot", snapshot)
        if interactive and snapshot["pending"]:
            pending = snapshot["pending"][0]
            if (
                pending["threadId"] != thread_id
                or pending["turnId"] != snapshot["thread"]["turnId"]
                or pending["scope"] != "once"
                or pending["choices"] != ["allowOnce", "deny"]
                or pending["action"].get("kind") not in ("demo", "command", "fileChange")
            ):
                sys.exit("Unknown approval. Nothing was authorized.")
            print("Review the action above. Type allowOnce or deny.", file=sys.stderr)
            answer = sys.stdin.readline().strip()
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
        thread = snapshot["thread"]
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
    url = urlsplit(os.getenv("LIL_CODE_URL", ""))
    if url.scheme != "http" or url.hostname != "127.0.0.1" or not url.port:
        sys.exit("Set LIL_CODE_URL to the local server's URL")
    token = os.getenv("LIL_CODE_TOKEN")
    if not token:
        sys.exit("Set LIL_CODE_TOKEN to a scoped access token")
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
    try:
        follow(args.thread_id, args.interactive)
    except Rejected as error:
        sys.exit(str(error))
    except (OSError, HTTPException):
        sys.exit("Connection lost. Check the snapshot before sending another command.")
