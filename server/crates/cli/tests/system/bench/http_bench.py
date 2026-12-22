"""Measure what a loopback HTTP client can observe through SSE and snapshots."""

from contextlib import closing
from http.client import HTTPConnection, HTTPException
import json
import math
import socket
import threading
import time


def distribution(samples):
    """Nearest ranks, including the sample count so small runs are visible."""
    values = sorted(samples)
    n = len(values)
    return dict(n=n, p50=round(values[math.ceil(n * .50) - 1], 3),
                p95=round(values[math.ceil(n * .95) - 1], 3), max=round(values[-1], 3))


class Busy(RuntimeError):
    """Explicit refusal before a command was accepted."""


class Client:
    """One event stream shared by all chats. A refresh hint carries no text."""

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

    def __enter__(self):
        self.connection = HTTPConnection("127.0.0.1", self.port, timeout=60)
        try:
            self.connection.request("GET", "/v1/events", headers=self.headers)
            self.stream = self.connection.getresponse()
            if self.stream.status != 200 or self.event() != b"ready":
                raise RuntimeError("SSE unavailable")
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

    def event(self):
        name = None
        while True:
            line = self.stream.readline(4096)
            if not line:
                return None
            if line.startswith(b"event:"):
                name = line[6:].strip()
            elif not line.strip() and name:
                return name

    def listen(self):
        try:
            while self.event() == b"changed":
                with self.condition:
                    self.sequence += 1
                    self.condition.notify_all()
        except (OSError, HTTPException):
            pass
        finally:
            with self.condition:
                self.disconnected = True
                self.condition.notify_all()

    def snapshots(self, receipt, sequence):
        """Capture sequence *before* sending. Coalesce hints received during a read."""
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
