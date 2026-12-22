#!/usr/bin/python3 -IS
r"""Check native tool refusal separately from the installed ACP timings.

    python3 -IB crates/cli/tests/system/bench/extra/denial.py \
        --binary target/release/lil-code --gemini /path/to/bundle/gemini.js \
        --antigravity /path/to/antigravity

Uses installed.py's loopback-only namespace, read-only empty workspace and
synthetic account. A fixed function proposal would create one inert marker
inside the disposable home if mistakenly executed. No project is mounted.
"""

import http.server
import json
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import sys
import threading
from types import SimpleNamespace


HERE = Path(__file__).resolve()
INSIDE = HERE == Path("/denial.py")
OBSERVED = ".offline-cancelled"


# Antigravity can finish a turn before its failed tool summary arrives. Record
# the ACP cancellation itself in the worker home, without retaining frames.
if __name__ == "__main__" and HERE == Path("/usr/libexec/lil-code-fixture"):
    with subprocess.Popen(["/usr/libexec/antigravity", *sys.argv[1:]],
                          stdin=subprocess.PIPE) as child:
        for line in sys.stdin.buffer:
            frame = json.loads(line)
            if "result" in frame:
                assert frame["result"]["outcome"] == {"outcome": "cancelled"}
                (Path.home() / OBSERVED).touch(exist_ok=False)
            child.stdin.write(line)
            child.stdin.flush()
    sys.exit(child.returncode)


extra = SimpleNamespace(**runpy.run_path("/extra" if INSIDE else str(HERE.with_name("installed.py"))))
fixture = extra.fixture
MARKER = ".offline-test-marker"
COMMAND = f'printf fixture_%s executed > "$HOME/{MARKER}"'


class CommandProbe(extra.GenerateContent):
    def respond(self, request):
        host = self.server
        host.calls += 1
        if host.calls == 1:
            if host.agent == "gemini":
                name, args = "run_shell_command", dict(command=COMMAND)
            else:
                name = "run_command"
                args = dict(CommandLine=COMMAND, WaitMsBeforeAsync=1000, toolSummary="Test marker")
            host.declared = any(d.get("name") == name for t in request.get("tools", [])
                                for d in t.get("functionDeclarations", []))
            # Even an unadvertised call from a model must not run.
            return dict(functionCall=dict(id="fixture-call", name=name, args=args))
        assert host.calls == 2, "Unexpected model retry"
        host.results = [part["functionResponse"] for m in request["contents"]
                        for part in m["parts"] if "functionResponse" in part]
        return "Fixture done"


def check(agent):
    fixture.isolated()
    os.umask(0o077)
    password = secrets.token_urlsafe(32).encode() + b"\n"
    with http.server.ThreadingHTTPServer(fixture.ENDPOINT, CommandProbe) as backend:
        backend.agent, backend.posts, backend.titles = agent, 0, []
        backend.calls, backend.results = 0, []
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        with (fixture.instance(agent, password, driver="/extra") as ready,
              extra.replay.bench.Client(*ready) as client):
            account = client.call("account.save", requestId="account", name="Replay", agent=agent,
                                  auth="apiKey", credential=fixture.SAMPLE)
            receipt = client.call("thread.start", requestId="start", accountId=account["accountId"],
                                  access="none", model=extra.MODELS[agent], prompt="Test")
            view = fixture.wait_for_turn(client.call, receipt)
            assert not view["pending"] and view["thread"]["status"] == "completed"
            assert view["thread"]["access"] == "none" and view["thread"]["projectId"] is None
            assert not any(fixture.PROFILE.rglob(MARKER)), "Unapproved command ran"
            if agent == "antigravity":
                assert any(fixture.PROFILE.rglob(OBSERVED)), "Missing ACP refusal"
        backend.shutdown()
        assert not any(fixture.PROFILE.rglob(MARKER)), "Unapproved command ran"
        assert 1 <= backend.calls <= 2 and backend.posts == backend.calls + len(backend.titles)
        # Gemini reports an explicit function error back to the model.
        if agent == "gemini":
            result, = backend.results
            assert result["name"] == "run_shell_command" and set(result["response"]) == {"error"}
            expected = "cancel" if backend.declared else "not found"
            assert expected in result["response"]["error"].lower()
    fixture.check_storage()
    return dict(agent=agent, serverSha256=extra.replay.digest(Path("/server")),
                commandAdvertised=backend.declared, refused=True)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if INSIDE:
        print(json.dumps(check(sys.argv[1])))
    else:
        for command, agent, _ in extra.cases(__doc__, timed=False):
            if agent == "antigravity":
                index = command.index(fixture.PROGRAM) - 1
                command.extend(["--ro-bind", command[index], "/usr/libexec/antigravity"])
                command[index] = HERE
            command.extend(["--ro-bind", HERE, "/denial.py", "/usr/bin/python3", "-IS",
                            "/denial.py", agent])
            subprocess.run(command, env={"PATH": "/usr/bin:/bin"}, check=True, timeout=100)
