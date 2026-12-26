"""Compare hint-driven reads with live text on two offline Miso builds."""

import argparse
from contextlib import closing, contextmanager
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import runpy
import secrets
import select
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

Client = runpy.run_path(str(Path(__file__).with_name("http_bench.py")))["Client"]
PROMPT = "stream 8000 60 15"


@contextmanager
def service(binary, root):
    command = [binary, "serve", "--profile", root / "profile", "--port", "0",
               "--passphrase-stdin", "--print-token"]
    with subprocess.Popen(command, cwd=root, env={}, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL) as process:
        try:
            with process.stdin:
                process.stdin.write(secrets.token_urlsafe(32).encode() + b"\n")
            if not select.select([process.stdout], [], [], 30)[0]:
                raise TimeoutError("Server startup timed out")
            ready = json.loads(process.stdout.readline())
            yield Client(urlsplit(ready["url"]), ready["token"]), process.pid
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


def cpu_ms(pid):
    """Sample user plus system CPU of just this server, without reading arguments."""
    if sys.platform == "linux":
        # Fields 14 and 15 follow the parenthesized process name (field 2).
        fields = Path(f"/proc/{pid}/stat").read_bytes().rsplit(b")", 1)[1].split()
        return 1000 * (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    # macOS reports cumulative CPU as minutes:seconds.hundredths.
    value = subprocess.check_output(["/bin/ps", "-p", str(pid), "-o", "time="],
                                    text=True, timeout=5, env={"LC_ALL": "C"})
    minutes, seconds = value.strip().split(":")
    return 1000 * (60 * int(minutes) + float(seconds))


def warm_up(client):
    """Take a baseline before even the first piece of the measured turn can run."""
    with client:
        receipt = client.call("thread.start", requestId="warm", agent="fake",
                              prompt="stream 60 60 0")
        for view, _ in client.snapshots(receipt, 0):
            if view["thread"]["status"] != "running":
                if view["thread"]["status"] != "completed" or len(reply(view)) != 60:
                    raise RuntimeError("Both builds need the scripted stream prompt")
                return view["seq"]


def reply(view):
    return b"".join(item["text"].encode() for item in view["entries"]
                    if item.get("role") == "assistant")


def event(stream):
    name = None
    data = None
    while True:
        line = stream.readline(16385)
        if not line or len(line) > 16384:
            raise RuntimeError("Missing or oversized SSE line")
        if line.startswith(b"event:"):
            name = line[6:].strip()
        elif line.startswith(b"data:"):
            data = json.loads(line[5:])
        elif not line.strip() and name:
            return name, data


def follow(client, stream, receipt, live):
    first = None
    joined = bytearray()
    reads = 0
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        name, data = event(stream)
        if live and name == b"text":
            if (data["threadId"] != receipt["threadId"] or data["turnId"] != receipt["turnId"]
                    or data["offset"] != len(joined) or not data["text"]):
                raise RuntimeError("Unexpected text or gap in reply")
            joined.extend(data["text"].encode())
            if first is None:
                first = time.monotonic()
            continue
        if name != b"changed":
            raise RuntimeError("Unexpected event")
        if live and first is None:
            # The start hint precedes the first delta. No refresh is needed.
            continue
        view = client.call("thread.read", threadId=receipt["threadId"])
        reads += 1
        text = reply(view)
        if first is None and text:
            first = time.monotonic()
        status = view["thread"]["status"]
        if status == "running" and not live:
            continue
        if (status != "completed" or view["thread"]["turnId"] != receipt["turnId"]
                or len(text) != 8000 or (live and joined != text)):
            raise RuntimeError("Incomplete or inconsistent scripted reply")
        return first, view["seq"], reads
    raise TimeoutError("No terminal snapshot")


def measure(binary, live):
    with tempfile.TemporaryDirectory(prefix="miso-stream-") as directory:
        with service(binary, Path(directory).resolve()) as (client, pid):
            baseline = warm_up(client)
            path = "/v1/events?text=true" if live else "/v1/events"
            with closing(HTTPConnection("127.0.0.1", client.port, timeout=15)) as conn:
                conn.request("GET", path, headers=client.headers)
                stream = conn.getresponse()
                if stream.status != 200 or event(stream)[0] != b"ready":
                    raise RuntimeError("Event stream unavailable")
                cpu = cpu_ms(pid)
                start = time.monotonic()
                receipt = client.call("thread.start", requestId="measure", agent="fake", prompt=PROMPT)
                first, final, reads = follow(client, stream, receipt, live)
                elapsed = time.monotonic() - start
                used = cpu_ms(pid) - cpu
    # Start saves thread, turn and user entry. Finish saves patch, turn and thread.
    saves = final - baseline - 6
    if saves < 1:
        raise RuntimeError("Unexpected store revision change")
    return dict(firstTextMs=round((first - start) * 1000, 3), serverCpuMs=round(used, 3),
                messageSaves=saves, revisionDelta=final - baseline, reads=reads,
                completedMs=round(elapsed * 1000, 3))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    args = parser.parse_args()
    before = args.before.resolve(strict=True)
    after = args.after.resolve(strict=True)
    print(json.dumps(dict(prompt=PROMPT, before=measure(before, False),
                          after=measure(after, True)), indent=2))


if __name__ == "__main__":
    main()
