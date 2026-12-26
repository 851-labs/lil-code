r"""Compare release binaries with installed Linux agents and private model replay.

python3 -IB crates/cli/tests/system/installed_bench.py --baseline /path/to/before \
    --candidate /path/to/after --codex /path/to/codex --opencode /path/to/opencode2

Requires unprivileged nested Bubblewrap, Python 3.11+ and native binaries.
Optional --claude also needs GCC. Each trial starts inside a fresh namespace.
Codex and OpenCode use test API keys. Claude gets a synthetic sign-in check.
All timed prompts pass through the real CLI, with no live provider access.

With --opencode alone, --separate-accounts saves a different account for each
chat. All accounts use the same synthetic key. Each conversation must keep
its own account ID, transcript and worker home, including after eviction.
Sample the process tree again 2.2 seconds after the first retained sample.

The first chat is cold. Open the additional chats, then loop over every
chat in order for each round of warm follow-ups. Warm describes chat history,
regardless of CLI process lifetime. Measure from HTTP submission to receipt,
parsed model request, first visible text and settlement. This includes the CLI
bridges and SSE-triggered reads. Boot and account setup happen before timing.
Build a second output with bench/peers/build.sh PEER DRIVER and pass
--native-driver DRIVER to remove Python startup from Codex and OpenCode.
Claude always uses a compiled launcher. The separate bridgeImportMs control
measures the selected launcher starting without a CLI. It is never subtracted.

Use --concurrent --sessions 4 to send each follow-up round as one wave.
All chats share a start time and SSE listener. Only these waves include
50 ms of model delay per request. Peak overlap counts simultaneous model
calls. Launch counts exclude Claude's synthetic auth checks and Codex's
non-generating preflight. Warm RSS is measured 100 ms after settlement.
The sampled peak can miss short-lived processes. Tree RSS includes the
server, agents, bridges and sandbox helpers, counting shared pages repeatedly.

Optional --idle-seconds 62 adds one wait per agent after the last measured
candidate run. Its idle record includes a tree snapshot and the first chat's
next turn, checked against the full history with no added model delay. The
extra turn, launches and request are separate from all comparison metrics.

Build order alternates. Pair zero warms caches and is excluded from summaries.
Pooled nearest-rank percentiles include sample counts. With a small sample
p95 can simply be the maximum. Paired changes use the median and median
absolute deviation of candidate minus baseline within-pair trial medians.
"""

import argparse
import base64
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, nullcontext
import hashlib
import http.server
import json
import os
from pathlib import Path
import re
import runpy
import secrets
from statistics import median
import subprocess
import sys
import threading
import time
from types import SimpleNamespace


HERE = Path(__file__).resolve()
INSIDE = HERE == Path("/benchmark.py")
DRIVER = "/driver" if INSIDE else HERE.with_name("installed.py")
HTTP = "/http_bench.py" if INSIDE else HERE.parent / "bench" / "http_bench.py"
fixture = SimpleNamespace(**runpy.run_path(str(DRIVER)))
bench = SimpleNamespace(**runpy.run_path(str(HTTP)))
MODELS = {"codex": fixture.MODEL, "opencode": "openai/" + fixture.MODEL,
          "claude": "claude-haiku-4-5-20251001"}
METRICS = ("acceptedMs", "modelRequestMs", "firstTextMs", "settledMs")
WAVE_DELAY_MS = 50
RSS_INTERVAL_MS = 25


def prompt(session):
    # No turn number. A follow-up must carry the earlier answers.
    return f"bench-{session:08x}"


def answer(session, turn):
    return f"reply-{session:08x}{turn:08x}"


def content(message, *, claude=False):
    value = message["content"]
    if isinstance(value, str):
        return value
    parts = []
    for block in value:
        text = block["text"]
        # Restricted Claude Code can prepend its own context to user input.
        if (claude and message["role"] == "user" and text.startswith("<system-reminder>")
                and text.rstrip().endswith("</system-reminder>")):
            assert "bench-" not in text and "reply-" not in text
            continue
        parts.append(text)
    return "".join(parts)


def identify(agent, body):
    assert body["stream"] is True
    claude = agent == "claude"
    assert body["model"] == (MODELS[agent] if claude else fixture.MODEL)
    transcript = []
    for item in body["messages" if claude else "input"]:
        assert item.get("type") not in ("function_call", "function_call_output")
        if item.get("role") not in ("user", "assistant"):
            continue
        text = content(item, claude=claude)
        if item["role"] == "user" and text.startswith("<environment_context>"):
            continue
        # A fresh process can receive bounded history as JSON in its first
        # prompt. A retained process sends the same history as messages.
        if not transcript and text.startswith("Earlier conversation (JSON):\n"):
            prefix, text = text.split("\n\nCurrent request:\n")
            prior = json.loads(prefix.removeprefix("Earlier conversation (JSON):\n"))
            assert prior["truncated"] is False and prior["turns"]
            for pair in prior["turns"]:
                assert len(pair) == 2
                transcript.extend(pair)
        transcript.append(dict(role=item["role"], text=text))
    match = re.fullmatch(r"bench-([0-9a-f]{8})", transcript[-1]["text"])
    assert match, "Missing conversation marker"
    # Include instructions, metadata and ignored content in the isolation check.
    ids = re.findall(r"(?:bench|reply)-([0-9a-f]{8})", json.dumps(body))
    assert set(ids) == {match[1]}, "A model request crossed conversation boundaries"
    session, turn = int(match[1], 16), len(transcript) // 2 + 1
    history = []
    for n in range(1, turn):
        history.extend([dict(role="user", text=prompt(session)),
                        dict(role="assistant", text=answer(session, n))])
    assert transcript == history + [dict(role="user", text=prompt(session))], "Wrong replay history"
    return session, turn


def messages(text):
    # Messages uses a different envelope from Responses but the same two chunks.
    start = dict(id="msg_" + text, type="message", role="assistant", model=MODELS["claude"],
                 content=[], stop_reason=None, stop_sequence=None, usage=dict(input_tokens=10, output_tokens=0))
    yield "message_start", dict(message=start)
    yield "content_block_start", dict(index=0, content_block=dict(type="text", text=""))
    for chunk in (text[:14], text[14:]):
        yield "content_block_delta", dict(index=0, delta=dict(type="text_delta", text=chunk))
    yield "content_block_stop", dict(index=0)
    yield "message_delta", dict(delta=dict(stop_reason="end_turn", stop_sequence=None),
                                usage=dict(output_tokens=3))
    yield "message_stop", {}


def claude_fixture():
    # The Linux login sandbox requires an ELF, even for a synthetic login.
    # Build only inside the outer namespace. The status reply is simulated.
    # The prompt goes to the installed binary with its original restrictions.
    fixture.isolated()
    home = Path("/tmp/home")
    # The baseline can be a build from before the rename to Miso.
    for name in ("miso", "lil-code"):
        login = home / ".local/share" / name / "claude"
        login.mkdir(mode=0o700, parents=True)
        (login / ".fixture").touch()
        (login / ".credentials.json").write_text("{}")
    driver = "/tmp/bridge"
    source = r"""
#include <net/if.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
    const char *dir = getenv("CLAUDE_CONFIG_DIR");
    struct if_nameindex *ifs = if_nameindex();
    if (!ifs || ifs[0].if_index != 1 || strcmp(ifs[0].if_name, "lo") || ifs[1].if_index ||
        !geteuid() || !dir ||
        (strcmp(dir, "/run/miso-claude") && strcmp(dir, "/run/lil-code-claude"))) return 1;
    char marker[64];
    snprintf(marker, sizeof marker, "%s/.fixture", dir);
    if (access(marker, F_OK)) return 1;
    if (argc < 6 || strcmp(argv[1], "--restricted") || strcmp(argv[2], "--strict-mcp-config") ||
        strcmp(argv[3], "--setting-sources") || strcmp(argv[4], "")) return 1;
    if (argc == 8 && !strcmp(argv[5], "auth") && !strcmp(argv[6], "status") && !strcmp(argv[7], "--json")) {
        puts("{\"loggedIn\":true,\"authMethod\":\"claude.ai\"}");
        return 0;
    }
    if (strcmp(argv[5], "-p") || setenv("ANTHROPIC_BASE_URL", BASE, 1) ||
        setenv("ANTHROPIC_API_KEY", KEY, 1)) return 1;
    snprintf(marker, sizeof marker, "%s/.bench-launch-XXXXXX", dir);
    if (!mkdtemp(marker)) return 1;
    argv[0] = PROGRAM;
    execv(PROGRAM, argv);
    return 1;
}
"""
    host, port = fixture.ENDPOINT
    defines = {"BASE": f"http://{host}:{port}", "KEY": fixture.SAMPLE, "PROGRAM": fixture.PROGRAM}
    flags = [f"-D{name}={json.dumps(value)}" for name, value in defines.items()]
    subprocess.run(["/usr/bin/gcc", "-x", "c", *flags, "-", "-o", driver],
                   input=source.encode(), check=True, timeout=30)
    return dict(home=home, driver=driver)


class Model(http.server.ThreadingHTTPServer):
    """Resolve a model request by its own transcript, independent of arrival order."""

    def __init__(self, agent, sessions, turns, concurrent):
        super().__init__(fixture.ENDPOINT, Replay)
        self.agent = agent
        self.concurrent = concurrent
        self.expected = {(s, t) for s in range(1, sessions + 1) for t in range(1, turns + 1)}
        self.lock = threading.Lock()
        self.failed = threading.Event()
        self.received = {}
        self.context = {}
        self.active = 0
        self.peak = {}

    def handle_error(self, request, client_address):
        self.failed.set()
        super().handle_error(request, client_address)

    @contextmanager
    def reply(self, body):
        received = time.monotonic()
        session, turn = key = identify(self.agent, body)
        with self.lock:
            assert key in self.expected and key not in self.received, "Unexpected or repeated model call"
            self.received[key] = received
            self.active += 1
            self.peak[turn] = max(self.peak.get(turn, 0), self.active)
        try:
            if self.concurrent and turn > 1:
                time.sleep(WAVE_DELAY_MS / 1000)
            yield answer(session, turn)
        finally:
            with self.lock:
                self.active -= 1


class Replay(fixture.Backend):
    # Codex retries a rejected upgrade for several seconds. Serve its native
    # Responses stream here, including the initial non-generating warm-up.
    # This fixture accepts only small, single-frame, masked text requests.
    disable_nagle_algorithm = True

    def do_GET(self):
        if self.server.agent != "codex":
            return super().do_GET()
        assert self.path == "/v1/responses" and self.headers["Upgrade"].lower() == "websocket"
        assert self.headers["Authorization"] == "Bearer " + fixture.SAMPLE
        # RFC 6455 §4.2.2 upgrade response, restricted to private replay.
        challenge = self.headers["Sec-WebSocket-Key"] + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
        accept = hashlib.sha1(challenge.encode(), usedforsecurity=False).digest()
        self.protocol_version = "HTTP/1.1"
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", base64.b64encode(accept).decode())
        self.end_headers()
        self.close_connection = True
        while True:
            try:
                header = self.rfile.read(2)
            except ConnectionResetError:
                return
            if not header or header[0] == 0x88:
                return
            opcode, size = header
            assert opcode in (0x81, 0x89, 0x8a) and size & 0x80
            size &= 0x7f
            assert opcode == 0x81 or size <= 125
            if size in (126, 127):
                size = int.from_bytes(self.rfile.read(2 if size == 126 else 8), "big")
            assert size < 4 * 1024 * 1024
            mask = self.rfile.read(4)
            request = bytes(c ^ mask[i % 4] for i, c in enumerate(self.rfile.read(size)))
            if opcode == 0x89:  # Keep an idle connection alive without generating text.
                self.wfile.write(bytes([0x8a, size]) + request)
            elif opcode == 0x81:
                self.websocket_reply(json.loads(request))

    def websocket_reply(self, request):
        assert request["type"] == "response.create" and request["stream"] is True
        previous = request.get("previous_response_id")
        if previous:
            with self.server.lock:
                request["input"] = self.server.context[previous] + request["input"]
        warmup = request.get("generate") is False
        with nullcontext("") if warmup else self.server.reply(request) as text:
            self.websocket_stream(request, text, warmup)

    def websocket_stream(self, request, text, warmup):
        frames = []
        for kind, fields in fixture.events(None, text):
            if warmup:
                if "response" not in fields:
                    continue
                fields["response"]["output"] = []
            if kind == "response.completed":
                response = fields["response"]
                with self.server.lock:
                    self.server.context[response["id"]] = request["input"] + response["output"]
            data = json.dumps(dict(type=kind, sequence_number=len(frames), **fields)).encode()
            size = bytes([len(data)]) if len(data) < 126 else b"\x7e" + len(data).to_bytes(2, "big")
            frames.append(b"\x81" + size + data)
        self.wfile.write(b"".join(frames))

    def do_POST(self):
        assert self.server.agent != "codex", "Unexpected HTTP fallback during Codex replay"
        if self.server.agent != "claude":
            return super().do_POST()
        size = int(self.headers.get("Content-Length", "0"))
        if self.headers.get("x-api-key") != fixture.SAMPLE:
            return self.send_error(401)
        if self.path.partition("?")[0] != "/v1/messages" or not 0 < size < 4 * 1024 * 1024:
            return self.send_error(400)
        self.replay(json.loads(self.rfile.read(size)))

    def replay(self, request):
        with self.server.reply(request) as text:
            self.stream(messages(text) if self.server.agent == "claude" else fixture.events(None, text))


def sample(client, backend, account, session, turn, previous, *, model=None, verify=None, wave=None):
    agent = backend.agent
    if previous:
        method = "turn.start"
        params = dict(threadId=previous["threadId"], expectedHeadTurnId=previous["turnId"])
    else:
        method = "thread.start"
        params = dict(accountId=account, model=model if model is not None else MODELS[agent])
    params.update(requestId=secrets.token_hex(16), prompt=prompt(session), access="none")
    expected = answer(session, turn)
    if verify:
        # The standalone GenerateContent fixture runs serially.
        backend.answer = expected
    sequence = client.sequence
    if wave:
        gate, clock = wave
        gate.wait(timeout=30)
        start = clock[0]
    else:
        start = time.monotonic()
    receipt = client.call(method, **params)
    accepted = time.monotonic()
    first = None
    for view, observed in client.snapshots(receipt, sequence):
        thread = view["thread"]
        assert thread["agent"] == agent and thread["accountId"] == account
        assert thread["projectId"] is thread["path"] is None and thread["access"] == "none"
        text = "".join(i["text"] for i in view["entries"] if i.get("role") == "assistant")
        assert expected.startswith(text)
        if text and first is None:
            first = observed
        if thread["status"] != "running":
            assert thread["status"] == "completed", view["turns"][-1]["error"]
            assert [(i["role"], i["text"]) for i in view["entries"]] == [
                ("user", prompt(session)), ("assistant", expected)]
            break
    assert first is not None
    if previous:
        assert previous["threadId"] == receipt["threadId"] and previous["turnId"] != receipt["turnId"]
    if verify:
        (requested, body), = backend.received
        backend.received.clear()
        verify(agent, body, session, turn)
    else:
        with backend.lock:
            requested = backend.received[session, turn]
    assert start <= requested <= first
    times = [round((t - start) * 1000, 3) for t in (accepted, requested, first, observed)]
    phase = "warm" if turn > 1 else "additional" if session > 1 else "cold"
    return receipt, dict(phase=phase, session=session, turn=turn, **dict(zip(METRICS, times)))


def rss(pid):
    # Only process metadata from the trial's own PID namespace. No argv or env.
    children, sizes = {}, {}
    for name in os.listdir("/proc"):
        if not name.isdecimal():
            continue
        try:
            rows = Path("/proc", name, "status").read_bytes().splitlines()
        except (FileNotFoundError, ProcessLookupError):
            continue  # The process exited during this sample.
        fields = {line.split()[0]: int(line.split()[1]) for line in rows
                  if line.startswith((b"PPid:", b"VmRSS:"))}
        if b"PPid:" in fields:
            children.setdefault(fields[b"PPid:"], []).append(int(name))
            sizes[int(name)] = fields.get(b"VmRSS:", 0)
    tree = [pid]
    for process in tree:
        tree.extend(children.get(process, ()))
    assert sizes[pid] > 0, "Server RSS unavailable"
    return dict(serverRssKiB=sizes[pid], treeRssKiB=sum(sizes[p] for p in tree),
                descendants=len(tree) - 1)


@contextmanager
def memory(pid, pool):
    readings = [rss(pid)]
    stopped = threading.Event()
    report = dict(ready=readings[0], intervalMs=RSS_INTERVAL_MS)

    def poll():
        while not stopped.wait(RSS_INTERVAL_MS / 1000):
            readings.append(rss(pid))

    sampler = pool.submit(poll)
    try:
        yield report
        # Allow transient launchers to exit before measuring retained workers.
        time.sleep(0.1)
    finally:
        stopped.set()
        sampler.result()
    readings.append(rss(pid))
    report.update(warm=readings[-1], sampledPeak=max(readings, key=lambda r: r["treeRssKiB"]),
                  samples=len(readings))


def save_accounts(client, agent, sessions, separate_accounts):
    assert not separate_accounts or agent == "opencode"
    credentials = (dict(auth="subscription") if agent == "claude" else
                   dict(auth="apiKey", credential=fixture.SAMPLE))
    accounts = []
    for slot in range(1, (sessions if separate_accounts else 1) + 1):
        name = f"Replay {slot}" if separate_accounts else "Replay"
        request = f"account-{slot}" if separate_accounts else "account"
        saved = client.call("account.save", name=name, agent=agent, requestId=request, **credentials)
        account = saved["accountId"]
        assert account and account not in accounts, "Expected distinct saved accounts"
        accounts.append(account)
    if agent == "claude":
        client.call("account.bind", accountId=accounts[0], connected=True, requestId="binding")
    return accounts if separate_accounts else accounts * sessions


def exercise(client, backend, accounts, turns, pool):
    samples, threads, waves = [], {}, []
    sessions = len(accounts)
    ids = range(1, sessions + 1)
    for turn in range(1, turns + 1):
        wave = None
        if backend.concurrent and turn > 1:
            clock = []
            wave = threading.Barrier(sessions, action=lambda: clock.append(time.monotonic())), clock

        def submit(session):
            return sample(client, backend, accounts[session - 1], session, turn, threads.get(session), wave=wave)

        results = list(pool.map(submit, ids) if wave else map(submit, ids))
        if wave:
            waves.append(dict(turn=turn, peakModelCalls=backend.peak[turn],
                              elapsedMs=max(row["settledMs"] for _, row in results)))
        for session, (receipt, row) in zip(ids, results, strict=True):
            threads[session] = receipt
            samples.append(row)
        assert len({v["threadId"] for v in threads.values()}) == sessions
    return samples, waves, threads[1]


def idle_probe(seconds, client, pid, backend, account, previous, turn):
    started = time.monotonic()
    time.sleep(seconds)
    waited = time.monotonic() - started
    footprint = rss(pid)
    with backend.lock:
        assert backend.received.keys() == backend.expected and not backend.active
        backend.expected.add((1, turn))
        backend.concurrent = False
    _, row = sample(client, backend, account, 1, turn, previous)
    row["phase"] = "afterIdle"
    return dict(seconds=seconds, waitedMs=round(waited * 1000, 3), memory=footprint, followUp=row)


def trial(agent, sessions, turns, concurrent, idle_seconds, separate_accounts=False):
    fixture.isolated()
    os.umask(0o077)
    password = secrets.token_urlsafe(32).encode() + b"\n"
    settings = claude_fixture() if agent == "claude" else dict(driver="/bench-driver")
    root = settings.get("home", fixture.PROFILE)

    def launch_counts():
        return Counter(marker.parent for marker in root.rglob(".bench-launch-*"))

    with Model(agent, sessions, turns, concurrent) as backend:
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        with (fixture.instance(agent, password, include_pid=True, **settings) as (url, token, pid),
              bench.Client(url, token) as client):
            accounts = save_accounts(client, agent, sessions, separate_accounts)
            with ThreadPoolExecutor(sessions + 1) as pool, memory(pid, pool) as usage:
                samples, waves, first = exercise(client, backend, accounts, turns, pool)
            homes = launch_counts()
            launches = homes.total()
            requests = len(backend.received)
            assert launches > 0 and requests == sessions * turns
            if separate_accounts:
                assert len(homes) == sessions and max(homes.values()) <= turns, "Unexpected worker sharing or relaunch"
                # Compare short bursts with the settled cache. No timed
                # turn includes this wait or the optional idle return.
                time.sleep(2.2)
                usage["afterBurst"] = rss(pid)
            if idle_seconds:
                idle = idle_probe(idle_seconds, client, pid, backend, accounts[0], first, turns + 1)
        backend.shutdown()
        assert backend.received.keys() == backend.expected and not backend.failed.is_set()
        assert backend.active == 0
    fixture.check_storage()
    controls = []
    if agent != "claude":
        for _ in range(3):
            started = time.monotonic()
            subprocess.run(["/bench-driver", "bench-imports", agent], env={}, stdout=subprocess.PIPE,
                           timeout=5, check=True)
            controls.append(1000 * (time.monotonic() - started))
    result = dict(samples=samples, launches=launches, modelRequests=requests, waves=waves,
                  memory=usage, bridgeImportMs=round(median(controls), 3) if controls else None)
    if separate_accounts:
        result.update(accountCount=len(set(accounts)), launchesPerHome=sorted(homes.values()))
    if idle_seconds:
        final = launch_counts()
        if separate_accounts:
            assert final.keys() == homes.keys(), "Returning chat changed worker homes"
        idle.update(launches=final.total() - launches, modelRequests=len(backend.received) - requests)
        assert idle["modelRequests"] == 1 and idle["launches"] in (0, 1)
        result["idle"] = idle
    return result


def digest(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def compare(args, agent, path):
    order = ["baseline", "candidate"]
    runs = []
    for pair in range(args.pairs + 1):
        for build in order:
            idle = args.idle_seconds if pair == args.pairs and build == "candidate" else 0
            cmd = fixture.namespace(getattr(args, build), path)
            if agent == "claude":
                cmd.extend(["--ro-bind", "/usr/include", "/usr/include",
                            "--ro-bind-try", "/usr/libexec/gcc", "/usr/libexec/gcc"])
            else:
                cmd.extend(["--ro-bind", args.native_driver or DRIVER, "/bench-driver"])
            cmd.extend(["--ro-bind", HERE, "/benchmark.py", "--ro-bind", HTTP, "/http_bench.py",
                        "/usr/bin/python3", "-IB", "/benchmark.py", agent, str(args.sessions),
                        str(args.turns), str(int(args.concurrent)), str(idle), str(int(args.separate_accounts))])
            print(f"{agent} pair {pair} {build}", file=sys.stderr, flush=True)
            timeout = 120 * (args.sessions * args.turns + bool(idle)) + idle
            result = subprocess.run(cmd, env={"PATH": "/usr/bin:/bin"}, timeout=timeout,
                                    check=True, stdout=subprocess.PIPE)
            runs.append(dict(build=build, pair=pair, **json.loads(result.stdout)))
        order.reverse()
    return dict(agent=agent, executableSha256=digest(path), model=MODELS[agent],
                launcherSha256=None if agent == "claude" else digest(args.native_driver or DRIVER),
                syntheticLogin=agent == "claude", runs=runs, summary=summarize(runs))


def summarize(runs):
    summary = {}
    by_build = {name: [r for r in runs if r["pair"] and r["build"] == name]
                for name in ("baseline", "candidate")}
    assert [r["pair"] for r in by_build["baseline"]] == [r["pair"] for r in by_build["candidate"]]
    for phase in ("cold", "additional", "warm"):
        if not any(s["phase"] == phase for s in runs[0]["samples"]):
            continue
        result = {}
        for metric in METRICS:
            values = {name: [[s[metric] for s in r["samples"] if s["phase"] == phase] for r in selected]
                      for name, selected in by_build.items()}
            delta = [median(b) - median(a) for a, b in zip(values["baseline"], values["candidate"], strict=True)]
            change = median(delta)
            result[metric] = {name: bench.distribution(t for row in rows for t in row)
                              for name, rows in values.items()}
            result[metric].update(pairedMedianMs=round(change, 3),
                                  pairedMadMs=round(median(abs(t - change) for t in delta), 3))
        summary[phase] = result
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--native-driver", type=Path,
                        help="Trusted Rust replay driver built by bench/peers/build.sh (Codex and OpenCode)")
    for agent in MODELS:
        parser.add_argument("--" + agent, type=Path)
    parser.add_argument("--sessions", type=int, help="Default 2 in serial or 4 with --concurrent")
    parser.add_argument("--turns", type=int, default=3)
    parser.add_argument("--concurrent", action="store_true",
                        help="Run follow-ups in parallel waves with 50 ms of model delay")
    parser.add_argument("--separate-accounts", action="store_true",
                        help="Save one synthetic account per chat (OpenCode only)")
    parser.add_argument("--idle-seconds", type=int, default=0,
                        help="Check one candidate return after idle per agent (default off)")
    parser.add_argument("--pairs", type=int, default=2, help="Measured pairs, excluding warm-up pair zero")
    args = parser.parse_args()
    if args.sessions is None:
        args.sessions = 4 if args.concurrent else 2
    agents = {name: getattr(args, name) for name in MODELS if getattr(args, name)}
    if sys.platform != "linux" or os.geteuid() == 0 or not agents:
        parser.error("Run as a regular Linux user with --codex, --opencode or --claude")
    if args.separate_accounts and set(agents) != {"opencode"}:
        parser.error("Use --separate-accounts with --opencode alone")
    if args.native_driver:
        args.native_driver = args.native_driver.resolve()
        if not args.native_driver.is_file() or not os.access(args.native_driver, os.X_OK):
            parser.error("Expected an executable replay driver")
        if set(agents) == {"claude"}:
            parser.error("Claude already uses a compiled launcher")
    if not (0 < args.sessions and 1 < args.turns <= 32 and args.pairs > 0 and args.pairs % 2 == 0):
        parser.error("Use one or more sessions, 2–32 turns and a positive even number of measured pairs")
    if args.concurrent and not 2 <= args.sessions <= 16:
        parser.error("Use 2–16 sessions with --concurrent")
    if args.idle_seconds < 0:
        parser.error("Idle seconds cannot be negative")
    report = dict(baselineSha256=digest(args.baseline), candidateSha256=digest(args.candidate),
                  warmupPair=0, pairs=args.pairs, sessions=args.sessions, turns=args.turns,
                  separateAccounts=args.separate_accounts,
                  concurrent=args.concurrent, followUpDelayMs=WAVE_DELAY_MS if args.concurrent else 0,
                  agents=[compare(args, name, path) for name, path in agents.items()])
    print(json.dumps(report))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if INSIDE:
        print(json.dumps(trial(sys.argv[1], int(sys.argv[2]), int(sys.argv[3]),
                               bool(int(sys.argv[4])), int(sys.argv[5]), bool(int(sys.argv[6])))))
    else:
        main()
