"""Independent HTTP client for the CLI reconnect test. Can only deny a demo action."""

from contextlib import closing
from http.client import HTTPConnection
import json
import os
import sys
from urllib.parse import urlencode, urlsplit
from uuid import uuid4

url = urlsplit(os.environ["MISO_URL"])
if not __debug__ or url.hostname != "127.0.0.1" or not url.port:
    sys.exit("Expected a local test server with assertions enabled")
headers = {"Authorization": "Bearer " + os.environ["MISO_TOKEN"], "Content-Type": "application/json"}
thread = sys.argv[1]


def call(method, **params):
    with closing(HTTPConnection("127.0.0.1", url.port, timeout=10)) as http:
        http.request("POST", "/v1/" + method, json.dumps(params).encode(), headers)
        response = http.getresponse()
        assert response.status == 200, (method, response.status)
        return json.load(response)


def report(kind, value):
    print(json.dumps({"type": kind, "data": value}), flush=True)


def review(snapshot):
    # The second process must find the same pending approval without a replay.
    action, = snapshot["pending"]
    assert action["threadId"] == thread and action["turnId"] == snapshot["thread"]["turnId"]
    assert action["action"]["kind"] == "demo" and action["scope"] == "once"
    assert action["choices"] == ["allowOnce", "deny"]
    assert sys.stdin.readline().strip() == "deny"
    call("approval.respond", requestId=str(uuid4()), threadId=thread, turnId=action["turnId"],
         approvalId=action["approvalId"], decision="deny")


assert call("server.hello")["version"] == 1
reviewing = sys.argv[2:] == ["review"]
with closing(HTTPConnection("127.0.0.1", url.port, timeout=10)) as stream:
    current = call("thread.read", threadId=thread, limit=1)
    query = urlencode({"after": current["cursor"]})
    stream.request("GET", "/v1/events?" + query, headers=headers)
    events = stream.getresponse()
    assert events.status == 200 and events.readline().startswith(b":")
    while True:
        report("snapshot", current)
        if reviewing and current["pending"]:
            review(current)
            reviewing = False
        if current["thread"]["status"] == "completed":
            report("review", call("changes.diff", threadId=thread, turnId=current["thread"]["turnId"]))
            break
        # Only the last visible frame of a group has an ID.
        for line in events:
            if line.startswith(b"id:"):
                break
            if line.strip() == b"event: reset":
                sys.exit("Unexpected gap while waiting for approval")
        else:
            sys.exit("Test event stream closed before completion")
        current = call("thread.read", threadId=thread, limit=1)
