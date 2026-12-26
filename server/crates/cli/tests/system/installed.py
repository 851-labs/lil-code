#!/usr/bin/python3 -IS
"""Test installed providers on Linux against local Responses events, without provider access."""

import json
import os
import socket
import sys


SAMPLE = "local-only-synthetic-credential"
PRIVATE = "private synthetic diagnostic"
MODEL = "gpt-5.2"
TEXT = "local fixture response"
COMMAND = "printf fixture_tool"
# Each test has its own network namespace. The bridge must work even when
# the sandbox gives the CLI an empty directory and never mounts /work.
ENDPOINT = ("127.0.0.1", 18183)
PROGRAM = "/usr/libexec/miso-fixture"
EDIT_TOOLS = {"list_files", "read_file", "search_files", "create_file", "write_file", "run_command"}


def isolated():
    if sys.platform != "linux" or socket.if_nameindex() != [(1, "lo")] or os.geteuid() == 0:
        raise SystemExit("The test needs an unprivileged, loopback-only Linux namespace")


def bridge():
    # Preserve provider stdin/stdout and the server's policies. Supply only an
    # isolated endpoint. Production builds do not need any test configuration.
    isolated()
    if sys.argv[0] == "/bench-driver":
        # The comparison uses empty, unique directories in disposable homes.
        # Never open a counter file left behind by another invocation.
        home = os.path.realpath(os.environ["HOME"], strict=True)
        assert home.startswith("/tmp/profile/workers/")
        os.mkdir(os.path.join(home, ".bench-launch-" + os.urandom(16).hex()), 0o700)
    url = f"http://{ENDPOINT[0]}:{ENDPOINT[1]}/v1"
    if sys.argv[1] == "acp":
        assert os.environ["OPENAI_API_KEY"] == SAMPLE
        config = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])
        rules = {rule["action"]: rule["effect"] for rule in config["permissions"]}
        if os.getcwd() != "/work":
            assert not os.path.exists("/work")
            assert all(rules[tool] == "deny" for tool in ("read", "glob", "grep", "shell", "edit"))
        else:
            assert rules["shell"] == rules["edit"] == "ask"
        config["providers"] = {"openai": {"settings": {"baseURL": url}}}
        os.environ["OPENCODE_CONFIG_CONTENT"] = json.dumps(config)
        os.execv(PROGRAM, [PROGRAM, "acp"])

    import subprocess

    assert not os.path.exists("/work")
    child = subprocess.Popen([PROGRAM, *sys.argv[1:]], stdin=subprocess.PIPE)
    for line in sys.stdin:
        frame = json.loads(line)
        if frame.get("method") == "account/login/start":
            assert frame["params"]["apiKey"] == SAMPLE
        if frame.get("method") in ("thread/start", "thread/resume"):
            params = frame["params"]
            if params.get("dynamicTools"):
                assert params["isolatedDynamicTools"] is True and params["ephemeral"] is True
                assert {tool["name"] for tool in params["dynamicTools"]} == EDIT_TOOLS
            params.setdefault("config", {})["openai_base_url"] = url
        child.stdin.write(json.dumps(frame).encode() + b"\n")
        child.stdin.flush()
    child.stdin.close()
    sys.exit(child.wait(10))


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[0] == "/bench-driver" and sys.argv[1:2] == ["bench-imports"]:
        isolated()
        if sys.argv[2] == "codex":
            import subprocess
        os._exit(0)
    if sys.argv[0] in ("/driver", "/bench-driver") and sys.argv[1:2] in (["app-server"], ["acp"]):
        bridge()


# The bridge runs on every CLI launch. Keep server and test imports off its
# startup path so they don't dominate the installed-agent timing comparison.
import argparse
import contextlib
import http.client
import http.server
from pathlib import Path
import secrets
import subprocess
import threading
import time
from urllib.parse import urlsplit
import uuid

PROFILE = Path("/tmp/profile")


def events(first_agent, text=TEXT):
    item_id = "msg_" + uuid.uuid4().hex
    msg = dict(id=item_id, type="message", role="assistant", status="in_progress", content=[])
    part = dict(type="output_text", text="", annotations=[], logprobs=[])
    done = dict(part, text=text)
    item = dict(msg, status="completed", content=[done])
    response = dict(
        id="resp_" + uuid.uuid4().hex,
        object="response",
        created_at=int(time.time()),
        status="in_progress",
        model=MODEL,
        error=None,
        output=[],
    )
    usage = dict(
        input_tokens=10,
        output_tokens=3,
        total_tokens=13,
        input_tokens_details={"cached_tokens": 0},
        output_tokens_details={"reasoning_tokens": 0},
    )
    final = dict(response, status="completed", output=[item], usage=usage)
    index = dict(output_index=0, item_id=item_id, content_index=0)
    yield "response.created", dict(response=response)
    yield "response.in_progress", dict(response=response)
    if first_agent:
        # The first request exercises an actual harmless tool. No provider
        # reply or user-supplied text is ever interpreted as a command.
        if first_agent == "codex":
            name = "run_command"
            arguments = dict(command=COMMAND)
        else:
            name = "shell"
            arguments = dict(command=COMMAND, workdir="/work")
        encoded = json.dumps(arguments)
        call = dict(
            type="function_call",
            id="fc_" + item_id,
            call_id="call_" + item_id,
            name=name,
            arguments="",
            status="in_progress",
        )
        yield "response.output_item.added", dict(output_index=0, item=call)
        yield "response.function_call_arguments.delta", dict(
            output_index=0, item_id=call["id"], delta=encoded
        )
        yield "response.function_call_arguments.done", dict(
            output_index=0, item_id=call["id"], arguments=encoded
        )
        result = dict(call, arguments=encoded, status="completed")
        yield "response.output_item.done", dict(output_index=0, item=result)
        yield "response.completed", dict(response=dict(final, output=[result]))
        return
    yield "response.output_item.added", dict(output_index=0, item=msg)
    yield "response.content_part.added", dict(**index, part=part)
    for chunk in (text[:14], text[14:]):
        yield "response.output_text.delta", dict(**index, delta=chunk, logprobs=[])
    yield "response.output_text.done", dict(**index, text=text, logprobs=[])
    yield "response.content_part.done", dict(**index, part=done)
    yield "response.output_item.done", dict(output_index=0, item=item)
    yield "response.completed", dict(response=final)


class Backend(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        # Exercise HTTP streaming fallback for clients offering WebSockets.
        self.send_error(426)

    def do_POST(self):
        if self.headers.get("Authorization") != "Bearer " + SAMPLE:
            self.send_error(401)
            return
        size = int(self.headers.get("Content-Length", "0"))
        if self.path != "/v1/responses" or not 0 < size < 4 * 1024 * 1024:
            self.send_error(400)
            return
        self.replay(json.loads(self.rfile.read(size)))

    def replay(self, request):
        first_agent = self.server.agent if not self.server.requests else None
        self.server.requests.append((request["model"], request["input"]))
        self.server.tools.append({tool.get("name", tool["type"]) for tool in request.get("tools", [])})
        if self.server.failure:
            status, kind, code = self.server.failure
            body = json.dumps(dict(error=dict(message=PRIVATE, type=kind, code=code))).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.stream(events(first_agent))

    def stream(self, frames):
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for n, (kind, fields) in enumerate(frames):
            data = json.dumps(dict(type=kind, sequence_number=n, **fields))
            self.wfile.write(f"event: {kind}\ndata: {data}\n\n".encode())
            self.wfile.flush()


@contextlib.contextmanager
def instance(agent, password, *, driver="/driver", home=None, include_pid=False):
    args = [
        "/server",
        "serve",
        "--profile",
        PROFILE,
        "--passphrase-stdin",
        "--print-token",
        "--" + agent,
        driver,
        "--provider-network",
    ]
    env = {} if home is None else {"HOME": home}
    process = subprocess.Popen(args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        process.stdin.write(password)
        process.stdin.close()
        ready = json.loads(process.stdout.readline())
        url = urlsplit(ready["url"])
        assert url.hostname == "127.0.0.1"
        ready = (url, ready["token"])
        yield (*ready, process.pid) if include_pid else ready
    finally:
        process.terminate()
        status = process.wait(15)
        assert status == 0


@contextlib.contextmanager
def server(agent, password):
    with instance(agent, password) as (url, token):
        headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}

        def call(method, **params):
            if method != "thread.read":
                params.setdefault("requestId", uuid.uuid4().hex)
            with contextlib.closing(
                http.client.HTTPConnection(url.hostname, url.port, timeout=10)
            ) as conn:
                conn.request("POST", "/v1/" + method, json.dumps(params).encode(), headers)
                reply = conn.getresponse()
                raw = reply.read()
                assert SAMPLE.encode() not in raw and PRIVATE.encode() not in raw
                assert reply.status == 200, (method, reply.status)
                return json.loads(raw)

        yield call


def wait_for_turn(call, receipt, command_agent=None):
    deadline = time.monotonic() + 50
    approved = False
    while time.monotonic() < deadline:
        snapshot = call("thread.read", threadId=receipt["threadId"])
        if snapshot["pending"]:
            (prompt,) = snapshot["pending"]
            assert command_agent and not approved and prompt["agent"] == command_agent
            assert prompt["threadId"] == receipt["threadId"] and prompt["cwd"] == "/work"
            assert prompt["scope"] == "once" and prompt["turnId"] == receipt["turnId"]
            action = prompt["action"]
            assert action["kind"] == "command" and action["cwd"] == "/work"
            assert action["command"] == COMMAND
            if command_agent == "codex":
                assert set(action) == {"kind", "cwd", "command", "isolatedCopy", "network"}
                assert action["isolatedCopy"] is True and action["network"] is False
            call(
                "approval.respond",
                **receipt,
                approvalId=prompt["approvalId"],
                decision="allowOnce",
            )
            approved = True
        elif snapshot["thread"]["status"] != "running":
            assert snapshot["turns"][-1]["turnId"] == receipt["turnId"]
            assert approved == (command_agent is not None)
            return snapshot
        time.sleep(0.1)
    raise TimeoutError("Provider did not finish the turn")


def check_recovery(backend, password, thread, failure, expected):
    prompt = f"Rejected sample {failure[0]}"
    backend.failure = failure
    with server(backend.agent, password) as call:
        failed = call("turn.start", threadId=thread, prompt=prompt)
        before = wait_for_turn(call, failed)
        assert before["thread"]["status"] == "failed"
        assert before["turns"][-1]["error"] == expected, before["turns"][-1]["error"]

    # A CLI can internally retry a rejected HTTP request. Count successful
    # requests only after the endpoint recovers and Miso restarts.
    backend.failure = None
    count = len(backend.requests)
    with server(backend.agent, password) as call:
        params = dict(requestId=uuid.uuid4().hex, **failed, expectedHeadTurnId=failed["turnId"])
        retry = call("turn.retry", **params)
        assert retry == call("turn.retry", **params)
        assert retry["threadId"] != thread
        after = wait_for_turn(call, retry)
        assert after["thread"]["status"] == "completed"
        assert after["entries"][-1]["text"] == TEXT
        assert call("thread.read", threadId=thread)["turns"] == before["turns"]
    assert len(backend.requests) == count + 1
    model, items = backend.requests[-1]
    assert model == MODEL and json.dumps(items).count(prompt) == 1
    return retry["threadId"]


def check_command(agent, results, output):
    if agent == "opencode":
        assert sum(tool["call"]["type"] == "command" for tool in results) == 1
        assert all(tool["output"] is None for tool in results)
        assert output.strip().endswith("fixture_tool")
        return

    # Codex dynamic tool results carry the owner's bounded command report.
    # Responses accepts either a string or a list of input text items.
    if isinstance(output, list):
        item, = output
        assert item["type"] == "input_text"
        output = item["text"]
    tool, = results
    result = json.loads(output)
    assert tool["call"] == dict(type="command", command=COMMAND, exitCode=result["exitCode"])
    assert tool["output"] == result["stdout"] + result["stderr"]
    assert result["isolatedCopy"] is True and result["network"] is False
    assert result["writesPersist"] is False and result["exitCode"] == 0
    assert result["stdout"] == "fixture_tool" and not result["stderr"]


def check_no_access(backend, password, account_id, model):
    count = len(backend.requests)
    with server(backend.agent, password) as call:
        receipt = call("thread.start", accountId=account_id, model=model, prompt="Text only sample")
        view = wait_for_turn(call, receipt)
        thread = view["thread"]
        assert thread["agent"] == backend.agent and thread["accountId"] == account_id
        assert thread["projectId"] is None and thread["path"] is None
        assert thread["access"] == view["turns"][-1]["access"] == "none"
        assert thread["status"] == "completed"
        assert [i["text"] for i in view["entries"] if i.get("role") == "assistant"] == [TEXT]
        assert not any(i["kind"] == "tool" for i in view["entries"])
    assert len(backend.requests) == count + 1
    if backend.agent == "codex":
        assert backend.tools[-1].isdisjoint(EDIT_TOOLS | {"exec_command", "shell", "shell_command"})


def check(agent):
    isolated()
    password = secrets.token_urlsafe(32).encode() + b"\n"
    with http.server.ThreadingHTTPServer(ENDPOINT, Backend) as backend:
        backend.requests = []
        backend.tools = []
        backend.agent = agent
        backend.failure = None
        Path("/work/sample.txt").write_text("sample\n")
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        for n in (1, 2):
            with server(agent, password) as call:
                if n == 1:
                    project = call("project.register", path="/work", trusted=True)
                    account = call("account.save", name="Fixture", agent=agent, auth="apiKey", credential=SAMPLE)
                    model = MODEL if agent == "codex" else "openai/" + MODEL
                    receipt = call(
                        "thread.start",
                        projectId=project["projectId"],
                        access="edit",
                        accountId=account["accountId"],
                        model=model,
                        prompt="First sample",
                    )
                    thread = receipt["threadId"]
                else:
                    receipt = call("turn.start", threadId=thread, prompt="Second sample")
                snapshot = wait_for_turn(call, receipt, command_agent=agent if n == 1 else None)
                assert snapshot["thread"]["status"] == "completed", snapshot["turns"][-1]["error"]
                assert snapshot["thread"]["access"] == snapshot["turns"][-1]["access"] == "edit"
                assert [i["text"] for i in snapshot["entries"] if i.get("role") == "assistant"] == [TEXT] * n
                if n == 1:
                    results = [i for i in snapshot["entries"] if i["kind"] == "tool"]
                else:
                    assert [i for i in snapshot["entries"] if i["kind"] == "tool"] == results
        assert [m for m, _ in backend.requests] == [MODEL] * 3, "Unexpected model or extra request"
        if agent == "codex":
            assert all(names == EDIT_TOOLS for names in backend.tools)
        first, result, follow_up = (items for _, items in backend.requests)
        assert "First sample" in json.dumps(first)
        output, = (i["output"] for i in result if i.get("type") == "function_call_output")
        check_command(agent, results, output)
        assert TEXT in json.dumps(follow_up) and "Second sample" in json.dumps(follow_up)
        check_no_access(backend, password, account["accountId"], model)
        for failure, expected in [
            ((401, "invalid_request_error", "invalid_api_key"), "reauth_required"),
            ((429, "insufficient_quota", "insufficient_quota"), "usage_limit"),
        ]:
            thread = check_recovery(backend, password, thread, failure, expected)
        backend.shutdown()
    check_storage()
    print(
        f"{agent} passed approved edit command, no-access chat, streaming, restart, resume, "
        "sign-in, quota, retry and credential checks"
    )


def check_storage():
    for path in PROFILE.rglob("*"):
        if not path.is_symlink() and path.is_file():
            assert SAMPLE.encode() not in path.read_bytes(), "Synthetic credential written to disk"


def namespace(binary, path):
    binary, path = binary.resolve(strict=True), path.resolve(strict=True)
    if not binary.is_file() or not path.is_file():
        raise ValueError("Expected individual files for the server and agent")
    # An outer namespace guards the entire test, including the local fixture.
    # The actual Miso worker still gets its own nested sandbox.
    cmd = [
        "/usr/bin/bwrap",
        "--die-with-parent",
        "--unshare-all",
        "--new-session",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]
    # Keep /usr/libexec private in this outer namespace. Only this fixture
    # executable is visible there, even to a worker without a checkout.
    for directory in ("/bin", "/lib", "/lib64", "/usr/bin", "/usr/lib", "/usr/lib64",
                      "/usr/share", "/etc/ld.so.cache"):
        cmd.extend(["--ro-bind-try", directory, directory])
    return cmd + [
        "--ro-bind", binary, "/server",
        "--ro-bind", path, PROGRAM,
        "--ro-bind", Path(__file__).resolve(), "/driver",
        "--dir", "/work",
        "--chdir", "/work",
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/miso"))
    parser.add_argument("--codex", type=Path)
    parser.add_argument("--opencode", type=Path)
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0 or not (args.codex or args.opencode):
        parser.error("Run as a regular Linux user with --codex or --opencode")
    for agent in ("codex", "opencode"):
        path = getattr(args, agent)
        if not path:
            continue
        cmd = namespace(args.binary, path) + ["/driver", "check", agent]
        subprocess.run(cmd, env={"PATH": "/usr/bin:/bin"}, timeout=340, check=True)


if __name__ == "__main__":
    if sys.argv[0] == "/driver" and sys.argv[1:2] == ["check"]:
        check(sys.argv[2])
    else:
        main()
