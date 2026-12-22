#!/usr/bin/python3 -IS
r"""Replay Google GenerateContent locally through Lil Code's real ACP workers.

    python3 -IB crates/cli/tests/system/bench/extra/installed.py \
        --binary target/release/lil-code --gemini /path/to/bundle/gemini.js \
        --antigravity /path/to/antigravity --sessions 2 --turns 3

Run unprivileged on Linux with nested Bubblewrap, Python 3.11+ and /usr/bin/node
20+. Supply either or both trusted releases. Use the dedicated extracted
gemini-cli-bundle.zip directory (v0.74.0) and the native CLI (1.5.32).
The test never downloads or signs in. A private namespace hosts a loopback
fixture. The actual worker still runs in Lil Code's own nested sandbox.
The last sample per conversation follows a clean service restart. Timings
include the bridge, CLI, loopback model and HTTP/SSE refresh, excluding boot.
Warm means a follow-up before restart. Launch counts measure actual process reuse.
"""

import argparse
import http.server
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import subprocess
import sys
import threading
import time
from types import SimpleNamespace


HERE = Path(__file__).resolve()
INSIDE = HERE == Path("/extra")
MODELS = {"gemini": "gemini-2.5-flash", "antigravity": "gemini-3.1-pro"}
TITLE = "gemini-3.1-flash-lite"


def bridge():
    # Only this bridge and the selected release are available to the worker.
    support = runpy.run_path("/usr/libexec/support.py")
    support["isolated"]()
    assert not Path("/work").exists()
    assert not any(Path.cwd().iterdir()) and not os.access(".", os.W_OK)
    assert "OPENAI_API_KEY" not in os.environ and "GOOGLE_API_KEY" not in os.environ
    program = Path(support["PROGRAM"])
    bundle = Path("/usr/libexec/gemini/gemini.js")
    gemini = bundle.is_file()
    args = sys.argv[1:]
    if args == ["--version"]:
        assert "GEMINI_API_KEY" not in os.environ
    else:
        assert args == (["--acp"] if gemini else ["acp", "--disable-telemetry"])
        assert os.environ["GEMINI_API_KEY"] == support["SAMPLE"]
        # One empty marker per launch, in the disposable worker home only.
        home = Path(os.environ["HOME"]).resolve(strict=True)
        assert home.is_relative_to(support["PROFILE"])
        (home / (".bench-launch-" + secrets.token_hex(8))).mkdir(mode=0o700)
    host, port = support["ENDPOINT"]
    os.environ["GOOGLE_GEMINI_BASE_URL"] = f"http://{host}:{port}"
    command = ["/usr/bin/node", bundle] if gemini else [program]
    os.execv(command[0], [*command, *args])


if __name__ == "__main__" and INSIDE and sys.argv[1:2] != ["trial"]:
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    bridge()


system = HERE.parents[2] if not INSIDE else Path("/")
replay = SimpleNamespace(**runpy.run_path(
    "/benchmark.py" if INSIDE else str(system / "installed_bench.py")))
fixture = replay.fixture


def verify(agent, body, session, turn):
    # Role order and each prior answer must survive worker reuse and restart.
    # Include agent-added context and metadata in the isolation check.
    ids = re.findall(r"(?:bench|reply)-([0-9a-f]{8})", json.dumps(body))
    assert set(ids) == {f"{session:08x}"}, "A model request crossed conversation boundaries"
    expected = []
    for n in range(1, turn + 1):
        expected.append(("user", replay.prompt(session)))
        if n < turn:
            expected.append(("model", replay.answer(session, n)))
    actual = []
    for message in body["contents"]:
        role, parts = message["role"], message["parts"]
        if agent == "gemini" and not actual and len(parts) == 2:
            context = parts[0]["text"]
            assert context.startswith("<session_context>\n") and context.endswith("</session_context>")
            parts = parts[1:]
        part, = parts
        assert set(part) == {"text"}
        text = part["text"]
        if agent == "antigravity" and role == "user":
            if (text.startswith("The following is a <SYSTEM_MESSAGE>")
                    and "stopped due to server restart" in text):
                assert "<USER_REQUEST>" not in text
                continue
            assert text.startswith("<USER_REQUEST>\n") and text.count("<USER_REQUEST>") == 1
            text, metadata = text.split("\n</USER_REQUEST>\n")
            assert metadata.startswith("<ADDITIONAL_METADATA>")
            text = text.removeprefix("<USER_REQUEST>\n")
        actual.append((role, text))
    assert actual == expected, "Unexpected model conversation"


class GenerateContent(fixture.Backend):
    def respond(self, request):
        self.server.received.append((time.monotonic(), request))
        return self.server.answer

    def do_POST(self):
        self.server.posts += 1
        response_id = f"sample-{self.server.posts}"
        size = int(self.headers.get("Content-Length", "0"))
        if self.headers.get("x-goog-api-key") != fixture.SAMPLE:
            return self.send_error(401)
        host = self.server
        wire = "gemini-3.1-pro-preview" if host.agent == "antigravity" else MODELS["gemini"]
        models = [wire, TITLE] if host.agent == "antigravity" else [wire]
        paths = {f"/v1beta/models/{m}:streamGenerateContent?alt=sse": m for m in models}
        if self.path not in paths or not 0 < size <= 16 * 1024 * 1024:
            return self.send_error(400)
        request = json.loads(self.rfile.read(size))
        model = paths[self.path]
        if model == TITLE:
            # Antigravity requests a separate title. Never consume a turn for it.
            instruction, = request["systemInstruction"]["parts"]
            assert instruction["text"].startswith("You are a conversation title generator.")
            assert "tools" not in request
            message, = request["contents"]
            assert message["role"] == "user"
            part, = message["parts"]
            host.titles.append(part["text"])
            answer = "Example title"
        else:
            answer = self.respond(request)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        parts = [answer] if isinstance(answer, dict) else [dict(text=answer[:7]), dict(text=answer[7:])]
        for n, part in enumerate(parts, 1):
            candidate = dict(content=dict(role="model", parts=[part]), index=0)
            event = dict(modelVersion=model, responseId=response_id, candidates=[candidate])
            if n == len(parts):
                candidate["finishReason"] = "STOP"
                event["usageMetadata"] = dict(promptTokenCount=20, candidatesTokenCount=5,
                                              totalTokenCount=25)
            self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())
            self.wfile.flush()


def trial(agent, sessions, turns):
    fixture.isolated()
    os.umask(0o077)
    password = secrets.token_urlsafe(32).encode() + b"\n"
    samples, threads, launches = [], {}, []
    with http.server.ThreadingHTTPServer(fixture.ENDPOINT, GenerateContent) as backend:
        backend.agent, backend.posts, backend.received, backend.titles = agent, 0, [], []
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        for restarting in (False, True):
            with (fixture.instance(agent, password, driver="/extra", include_pid=True) as instance,
                  replay.bench.Client(*instance[:2]) as client):
                if not restarting:
                    account = client.call("account.save", name="Replay", agent=agent,
                                          auth="apiKey", credential=fixture.SAMPLE,
                                          requestId="account")["accountId"]
                for turn in ([turns + 1] if restarting else range(1, turns + 1)):
                    for session in range(1, sessions + 1):
                        threads[session], row = replay.sample(
                            client, backend, account, session, turn, threads.get(session),
                            model=MODELS[agent], verify=verify)
                        if restarting:
                            row["phase"] = "resumed"
                        samples.append(row)
                assert len({v["threadId"] for v in threads.values()}) == sessions
                if restarting:
                    # Keep the offline --version probe outside the timed turns.
                    info = client.call("agent.inspect", agent=agent, accountId=account)
                    assert info["status"] == "keyConfigured" and info["ready"] is False
                    assert re.fullmatch(r"[0-9]+[.][0-9]+[.][0-9]+", info["version"])
                else:
                    time.sleep(0.1)
                    retained = replay.rss(instance[2])
            count = sum(1 for _ in fixture.PROFILE.rglob(".bench-launch-*"))
            launches.append(count - sum(launches))
        backend.shutdown()
        assert backend.posts == len(samples) + len(backend.titles) and not backend.received
        titles = [replay.prompt(i + 1) for i in range(sessions)] if agent == "antigravity" else []
        assert sorted(backend.titles) == sorted(titles), "Unexpected title requests"
    fixture.check_storage()
    assert sessions <= launches[0] <= sessions * turns and launches[1] == sessions
    summary = {phase: {name: replay.bench.distribution(
        row[name] for row in samples if row["phase"] == phase) for name in replay.METRICS}
        for phase in sorted({s["phase"] for s in samples})}
    return dict(agent=agent, cliVersion=info["version"], model=MODELS[agent],
                serverSha256=replay.digest(Path("/server")), titleRequests=len(titles),
                launchesBeforeRestart=launches[0], launchesAfterRestart=launches[1],
                samples=samples, summary=summary, retained=retained)


def bindings(binary, agent, path):
    command = fixture.namespace(binary, path)
    if agent == "gemini":
        # Bind the bundle entry and its companion assets, never the parent
        # directory. A CLI installed in a broad shared path may have neighbors.
        for item in sorted(path.parent.iterdir()):
            if item.name in ("gemini.js", "policies", "worker", "builtin", "bundled") or re.fullmatch(
                    r"[\w-]+-[A-Z0-9]{8}\.js", item.name):
                if item.is_symlink():
                    raise ValueError("Use files extracted from the official Gemini bundle")
                command.extend(["--ro-bind", item, "/usr/libexec/gemini/" + item.name])
    return command + ["--ro-bind", system / "installed.py", "/usr/libexec/support.py",
                      "--ro-bind", system / "installed_bench.py", "/benchmark.py",
                      "--ro-bind", system / "bench/http_bench.py", "/http_bench.py",
                      "--ro-bind", HERE, "/extra"]


def cases(description, *, timed):
    parser = argparse.ArgumentParser(description=description,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--gemini", type=Path)
    parser.add_argument("--antigravity", type=Path)
    if timed:
        parser.add_argument("--sessions", type=int, default=2)
        parser.add_argument("--turns", type=int, default=3)
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0 or not (args.gemini or args.antigravity):
        parser.error("Run as a regular Linux user with --gemini or --antigravity")
    if timed and not (1 <= args.sessions <= 16 and 2 <= args.turns <= 32):
        parser.error("Use 1–16 sessions and 2–32 turns per session")
    for agent in MODELS:
        path = getattr(args, agent)
        if not path:
            continue
        path = path.resolve(strict=True)
        if not path.is_file() or (agent == "gemini" and path.name != "gemini.js"):
            parser.error("Use the extracted gemini.js bundle entry or native Antigravity executable")
        yield bindings(args.binary, agent, path), agent, args


def main():
    for command, agent, args in cases(__doc__, timed=True):
        command.extend(["/extra", "trial", agent, str(args.sessions), str(args.turns)])
        subprocess.run(command, env={"PATH": "/usr/bin:/bin"}, check=True,
                       timeout=120 * args.sessions * (args.turns + 1))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if INSIDE:
        print(json.dumps(trial(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))))
    else:
        main()
