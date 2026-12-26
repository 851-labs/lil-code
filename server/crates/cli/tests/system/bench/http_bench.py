"""Measure what a loopback HTTP client can observe through SSE and snapshots."""

from contextlib import closing
from http.client import HTTPConnection, HTTPException
import json
import math
import socket
import threading
import time
from urllib.parse import urlencode


def distribution(samples):
    """Nearest ranks, including the sample count so small runs are visible."""
    values = sorted(samples)
    n = len(values)
    return dict(n=n, p50=round(values[math.ceil(n * .50) - 1], 3),
                p95=round(values[math.ceil(n * .95) - 1], 3), max=round(values[-1], 3))


class Busy(RuntimeError):
    """Explicit refusal before a command was accepted."""


def read_group(stream):
    """Read one complete commit, even when HTTP splits a frame."""
    group = []
    frame = {}
    size = 0
    frame_bytes = 0
    while True:
        line = stream.readline(16 * 1024 * 1024 + 1)
        if not line:
            raise RuntimeError("Change stream disconnected")
        if line.startswith(b":") or (not line.strip() and not frame):
            continue
        frame_bytes += len(line)
        field, _, value = line.partition(b":")
        if field in (b"event", b"id", b"data"):
            frame[field] = value.strip()
        if line.strip():
            continue
        name = frame[b"event"]
        if name == b"text" and frame_bytes > 16 * 1024:
            raise RuntimeError("Oversized live text frame")
        frame_bytes = 0
        if name == b"reset":
            raise RuntimeError("Unexpected gap in change stream")
        size += len(frame[b"data"])
        if size > 16 * 1024 * 1024 or len(group) >= 8192:
            raise RuntimeError("Oversized change group")
        data = json.loads(frame[b"data"])
        if name != data["type"].encode() or (group and data["cursor"] != group[0]["cursor"]):
            raise RuntimeError("Inconsistent change group")
        group.append(data)
        if b"id" in frame:
            if frame[b"id"] != data["cursor"].encode():
                raise RuntimeError("Unexpected resume ID")
            return group
        frame.clear()


class Client:
    """One change stream shared by all chats."""

    def __init__(self, endpoint, token):
        if endpoint.scheme != "http" or endpoint.hostname != "127.0.0.1" or not endpoint.port:
            raise RuntimeError("Expected a loopback server")
        self.port = endpoint.port
        self.headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
        self.condition = threading.Condition()
        self.sequence = 0
        self.disconnected = False

    def call(self, method, **params):
        with closing(HTTPConnection("127.0.0.1", self.port, timeout=60)) as conn:
            conn.request("POST", "/v1/" + method, json.dumps(params).encode(), self.headers)
            reply = conn.getresponse()
            if reply.status == 409 and json.load(reply)["error"]["code"] == "busy":
                raise Busy(f"{method} returned busy")
            if reply.status != 200:
                raise RuntimeError(f"{method} returned HTTP {reply.status}")
            return json.load(reply)

    def changes(self, connection):
        query = urlencode({"after": self.call("workspace.read")["cursor"]})
        connection.request("GET", "/v1/events?" + query, headers=self.headers)
        stream = connection.getresponse()
        if stream.status != 200 or not stream.readline().startswith(b":"):
            raise RuntimeError("Change stream unavailable")
        return stream

    def __enter__(self):
        self.connection = HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            self.stream = self.changes(self.connection)
            self.reader = threading.Thread(target=self.listen, daemon=True)
            self.reader.start()
            return self
        except BaseException:
            self.connection.close()
            raise

    def __exit__(self, *_):
        try:
            if self.connection.sock:
                self.connection.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.reader.join(5)
        self.connection.close()

    def listen(self):
        try:
            while True:
                read_group(self.stream)
                with self.condition:
                    self.sequence += 1
                    self.condition.notify_all()
        except (OSError, HTTPException, RuntimeError):
            pass
        finally:
            with self.condition:
                self.disconnected = True
                self.condition.notify_all()

    def snapshots(self, receipt, sequence):
        """Capture sequence *before* sending. Coalesce groups received during a read."""
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            with self.condition:
                self.condition.wait_for(lambda: self.disconnected or self.sequence > sequence,
                                        deadline - time.monotonic())
                if self.disconnected:
                    raise RuntimeError("SSE disconnected")
                if self.sequence == sequence:
                    break
                sequence = self.sequence
            view = self.call("thread.read", threadId=receipt["threadId"], limit=1)
            observed = time.monotonic()
            if view["thread"]["turnId"] != receipt["turnId"] or view["pending"]:
                raise RuntimeError("Unexpected turn or approval")
            yield view, observed
        raise TimeoutError("No terminal snapshot")
