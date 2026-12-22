r"""Benchmark a real Lil Code service with the offline stdio peer, never a model.

From server/ after building lil-code, run

    bench=crates/cli/tests/system/bench
    lab=$(mktemp -d)
    "$bench/peers/build.sh" "$lab/peer"
    python3 -IB "$bench/run.py" --binary target/release/lil-code --agent codex \
        --executable "$lab/peer" --count 8 --rounds 3 --repeats 5 --idle 1

Repeat with opencode. For claude on Linux, use an unprivileged test user and
a loopback-only namespace. The fixture never opens sockets. Claude needs the
subscription admission flag and a private, synthetic login placeholder.

    bwrap --unshare-net --unshare-pid --ro-bind / / --dev /dev --proc /proc --bind "$lab" "$lab" --setenv TMPDIR "$lab" \
        -- python3 -IB "$bench/run.py" --binary target/release/lil-code \
        --agent claude --executable "$lab/peer" --count 4

Each repeat creates N chats in sequence. One cold chat is followed by N−1
additional chats, serial warm turns on the first and concurrent waves on all N.
After idle, test cancellation, peer failure and abrupt service death, each
followed by a verified continuation. Check the full transcript after restart.

JSON reports nearest-rank percentiles from dispatch to HTTP receipt, first
assistant text and settlement visible via SSE-triggered reads. The latter
two may coincide. A wave includes any wait for a free slot after HTTP busy.
Process-tree RSS sums shared pages repeatedly. Sampling can miss short-lived
helpers. Keep parameters, host, fixture and build settings fixed for comparisons.
"""

import argparse
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import json
import mmap
import os
from pathlib import Path
import runpy
import secrets
import select
import socket
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import urlsplit

http = runpy.run_path(str(Path(__file__).with_name("http_bench.py")))
KEY = "local-synthetic-test-key"
MARKER = b"lil-code-bench-peer-v1\n"


@contextmanager
def service(options, root, password):
    flags = ["--" + options.agent, options.executable]
    if options.agent == "claude":
        flags.append("--provider-network")  # Only inside a loopback-only namespace.
    cmd = [options.binary, "serve", "--profile", root / "profile", "--port", "0",
           "--passphrase-stdin", "--print-token", *flags]
    start = time.monotonic()
    with subprocess.Popen(cmd, env={"HOME": str(root / "home")}, cwd=root,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as process:
        try:
            process.stdin.write(password + b"\n")
            process.stdin.close()
            if not select.select([process.stdout], [], [], 60)[0]:
                raise TimeoutError("Server startup")
            line = process.stdout.readline()
            if not line:
                raise RuntimeError("Server failed to start")
            ready = json.loads(line)
            with http["Client"](urlsplit(ready["url"]), ready["token"]) as client:
                yield client, process, start
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(40)
                except subprocess.TimeoutExpired:
                    process.kill()
                    raise
                if process.returncode:
                    raise RuntimeError("Server failed to stop cleanly")


def save_account(client, agent):
    auth = dict(auth="subscription") if agent == "claude" else dict(auth="apiKey", credential=KEY)
    account = client.call("account.save", requestId="save", name="Fixture", agent=agent, **auth)
    aid = account["accountId"]
    if agent == "claude":
        client.call("account.bind", requestId="bind", accountId=aid, connected=True)
    return aid


class Chat:
    def __init__(self, number, agent, account):
        self.number = number
        self.agent = agent
        self.account = account
        self.thread_id = None
        self.history = []

    def send(self, client, kind="bench", wave=None):
        tag = f"{self.number:08x}{len(self.history) + 1:08x}"
        hold = kind in ("cancel", "lost")
        prompt = ("hold" if hold else kind) + "-" + tag
        expected = ("holding-" if hold else "reply-") + tag if kind != "crash" else ""
        params = dict(prompt=prompt, requestId=tag, access="none")
        if self.thread_id:
            method = "turn.start"
            params.update(threadId=self.thread_id, expectedHeadTurnId=self.history[-1][0])
        else:
            method = "thread.start"
            params.update(accountId=self.account)
            if self.agent == "opencode":
                params.update(model="openai/test")
        if wave:
            barrier, settled = wave
            barrier.wait(60)
        started = time.monotonic()
        retries = 0
        retry_wait = 0
        while True:
            sequence = client.sequence
            try:
                receipt = client.call(method, **params)
                break
            except http["Busy"]:
                # At most 16 turns can be active. Wait for a real settlement
                # and retry the identical command. Include the wait in latency.
                waiting = time.monotonic()
                if not wave or retries >= barrier.parties or not settled.acquire(timeout=60):
                    raise
                retries += 1
                retry_wait += elapsed(waiting)
        timing = dict(acceptedMs=elapsed(started))
        if wave:
            timing.update(busyRetries=retries, retryWaitMs=retry_wait)
        if self.thread_id and self.thread_id != receipt["threadId"]:
            raise RuntimeError("Follow-up switched threads")
        self.thread_id = receipt["threadId"]
        cancel = None
        for view, observed in client.snapshots(receipt, sequence):
            turn, = view["turns"]
            status, error = turn["status"], turn["error"]
            text = "".join(i["text"] for i in view["items"] if i["role"] == "assistant")
            if not expected.startswith(text):
                raise RuntimeError("Unexpected assistant text")
            if text:
                timing.setdefault("firstTextMs", 1000 * (observed - started))
            if hold and text == expected and status == "running" and not cancel:
                if kind == "lost":
                    # The caller kills its own service while this turn is running.
                    status, error = "interrupted", "worker_lost"
                    self.lost = params, receipt
                    break
                cancel = time.monotonic()
                client.call("turn.cancel", requestId="cancel-" + tag, **receipt)
            if status in ("running", "stopping"):
                continue
            target = {"bench": ("completed", None), "crash": ("failed", "worker_failed"),
                      "cancel": ("cancelled", None)}.get(kind)
            if (status, error) != target or text != expected:
                raise RuntimeError(f"Unexpected {kind} status or reply")
            timing["settledMs"] = 1000 * (observed - started)
            if kind == "cancel":
                timing["cancelToSettledMs"] = 1000 * (observed - cancel)
            break
        self.history.append((receipt["turnId"], status, error, prompt, expected))
        if wave:
            settled.release()
        return timing

    def verify(self, client):
        view = client.call("thread.read", threadId=self.thread_id, limit=100)
        thread = view["thread"]
        if (view["pending"] or view["before"] or thread["agent"] != self.agent
                or thread["accountId"] != self.account or thread["access"] != "none"
                or thread["projectId"] is not None or thread["path"] is not None
                or thread["turnId"] != self.history[-1][0] or thread["status"] != self.history[-1][1]):
            raise RuntimeError("Unexpected conversation metadata")
        turns = [(t["turnId"], t["status"], t["error"]) for t in view["turns"]]
        if turns != [row[:3] for row in self.history]:
            raise RuntimeError("Turn history changed")
        items = [(i["turnId"], i["role"], i["text"]) for i in view["items"]]
        expected = [(tid, role, text) for tid, _, _, prompt, reply in self.history
                    for role, text in (("user", prompt), ("assistant", reply)) if text]
        if items != expected:
            raise RuntimeError("Transcript did not match the generated conversations")


def elapsed(started):
    return 1000 * (time.monotonic() - started)


def resources(pid):
    # Avoid command lines and environments. Include sandbox helpers in the tree.
    rows = subprocess.check_output(["/bin/ps", "-axo", "pid=,ppid=,rss="], env={}, timeout=10)
    rss = {}
    children = defaultdict(list)
    for row in rows.splitlines():
        child, parent, size = map(int, row.split())
        rss[child] = size
        children[parent].append(child)
    tree = [pid]
    for member in tree:
        tree.extend(children[member])
    return dict(serverRssKiB=rss[pid], treeRssKiB=sum(rss[p] for p in tree),
                descendants=len(tree) - 1)


@contextmanager
def sample(pid, interval, usage):
    readings = [resources(pid)]
    usage["ready"].append(readings[0])
    stop = threading.Event()

    def poll():
        while interval and not stop.wait(interval / 1000):
            readings.append(resources(pid))

    with ThreadPoolExecutor(1) as pool:
        sampler = pool.submit(poll)
        try:
            yield
        finally:
            stop.set()
            sampler.result()
    readings.append(resources(pid))
    usage["afterWaves"].append(readings[-1])
    peak = {key: max(row[key] for row in readings) for key in readings[0]}
    usage["sampledPeak"].append(dict(peak, samples=len(readings)))


def exercise(options, root, samples, usage):
    password = secrets.token_urlsafe(32).encode()
    home = root / "home"
    home.mkdir(mode=0o700)
    if options.agent == "claude":
        login = home / ".local/share/lil-code/claude/.credentials.json"
        login.parent.mkdir(mode=0o700, parents=True)
        login.write_bytes(b"{}")
        login.chmod(0o600)
    with service(options, root, password) as (client, process, start):
        samples["startup"].append(dict(readyMs=elapsed(start)))
        account = save_account(client, options.agent)
        chats = [Chat(i + 1, options.agent, account) for i in range(options.count)]
        first = chats[0]
        with sample(process.pid, options.sample_ms, usage):
            samples["cold"].append(first.send(client))
            for chat in chats[1:]:
                samples["additional"].append(chat.send(client))
            for _ in range(options.rounds):
                samples["warm"].append(first.send(client))
            with ThreadPoolExecutor(options.count) as pool:
                for _ in range(options.rounds):
                    wave = threading.Barrier(options.count), threading.Semaphore(0)
                    results = pool.map(lambda c: c.send(client, wave=wave), chats)
                    samples["wave"].extend(results)
        time.sleep(options.idle)
        usage["idle"].append(resources(process.pid))
        samples["idleReturn"].append(first.send(client))
        samples["cancel"].append(first.send(client, "cancel"))
        samples["afterCancel"].append(first.send(client))
        samples["crash"].append(first.send(client, "crash"))
        samples["afterCrash"].append(first.send(client))
        samples["beforeRestart"].append(first.send(client, "lost"))
        usage["active"].append(resources(process.pid))
        process.kill()
        process.wait(30)
    with service(options, root, password) as (client, _, start):
        ready = elapsed(start)
        first.verify(client)
        samples["restart"].append(dict(readyMs=ready, recoveredMs=elapsed(start)))
        params, receipt = first.lost
        if client.call("turn.start", **params) != receipt:
            raise RuntimeError("Lost turn was resubmitted")
        samples["afterRestart"].append(first.send(client))
        threads = client.call("thread.list")["threads"]
        if len(threads) != len(chats) or {t["threadId"] for t in threads} != {c.thread_id for c in chats}:
            raise RuntimeError("Unexpected conversations after restart")
        for chat in chats:
            chat.verify(client)


def summarize(samples):
    return {phase: {key: http["distribution"]([row[key] for row in rows]) for key in rows[0]}
            for phase, rows in samples.items()}


def digest(path, *, fixture=False):
    with path.open("rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data:
        # Reject a mistaken path to a real CLI before running anything.
        if fixture and data.find(MARKER.strip()) < 0:
            raise RuntimeError("Use the compiled benchmark peer")
        return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--agent", choices=("codex", "opencode", "claude"), required=True)
    parser.add_argument("--executable", type=Path, required=True, help="Output of peers/build.sh")
    parser.add_argument("--count", type=int, choices=(1, 4, 8, 32), default=4, help="Concurrent chats")
    parser.add_argument("--repeats", type=int, default=3, help="Fresh profiles")
    parser.add_argument("--rounds", type=int, default=3, help="Warm turns and concurrent waves")
    parser.add_argument("--idle", type=float, default=1, help="Seconds before returning to the first chat")
    parser.add_argument("--sample-ms", type=int, default=50,
                        help="Process sampling interval in ms, 0 for checkpoints only")
    options = parser.parse_args()
    if options.repeats < 1 or not 1 <= options.rounds <= 32 or not 0 <= options.idle <= 86400:
        parser.error("Use positive repeats, 1–32 rounds and 0–86400 idle seconds")
    if not 0 <= options.sample_ms <= 60000:
        parser.error("Use 0–60000 ms for process sampling")
    if options.agent == "claude" and (sys.platform != "linux" or os.geteuid() == 0
                                       or socket.if_nameindex() != [(1, "lo")]):
        parser.error("Claude requires an unprivileged, loopback-only Linux namespace")
    options.binary = options.binary.resolve(strict=True)
    options.executable = options.executable.resolve(strict=True)
    os.umask(0o077)
    binary_hash = digest(options.binary)
    peer_hash = digest(options.executable, fixture=True)
    with tempfile.TemporaryDirectory(prefix="lil-peer-") as home:
        marker = subprocess.run([options.executable, "--bench-fixture"], env={"HOME": home},
                                cwd=home, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                stderr=subprocess.DEVNULL, timeout=10)
        if marker.returncode or marker.stdout != MARKER:
            raise RuntimeError("Use the compiled benchmark peer")
    samples = defaultdict(list)
    usage = defaultdict(list)
    for _ in range(options.repeats):
        with tempfile.TemporaryDirectory(prefix="lil-bench-") as directory:
            exercise(options, Path(directory).resolve(), samples, usage)
    print(json.dumps(dict(agent=options.agent, platform=sys.platform, count=options.count,
                          binarySha256=binary_hash, peerSha256=peer_hash,
                          repeats=options.repeats, rounds=options.rounds, idleSeconds=options.idle,
                          sampleMs=options.sample_ms, resources=summarize(usage),
                          busyRetries=sum(row["busyRetries"] for row in samples["wave"]),
                          phases=summarize(samples)), sort_keys=True))


if __name__ == "__main__":
    try:
        main()
    except RuntimeError as error:
        raise SystemExit(str(error)) from None
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        raise SystemExit("Benchmark failed with " + type(error).__name__) from None
