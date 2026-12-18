#!/usr/bin/python3 -I
"""Test installed providers on Linux against local Responses events, without provider access."""

import argparse
import contextlib
import http.client
import http.server
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import threading
import time
from urllib.parse import urlsplit
import uuid


SAMPLE = "local-only-synthetic-credential"
PRIVATE = "private synthetic diagnostic"
MODEL = "gpt-5.2"
TEXT = "local fixture response"
COMMAND = "printf fixture_tool"
PROFILE = Path("/tmp/profile")


def isolated():
    if sys.platform != "linux" or socket.if_nameindex() != [(1, "lo")] or os.geteuid() == 0:
        raise SystemExit("The test needs an unprivileged, loopback-only Linux namespace")


def bridge():
    # Preserve provider stdin/stdout and the server's policies. Supply only an
    # isolated endpoint. Production builds do not need any test configuration.
    isolated()
    url = "http://127.0.0.1:" + Path("/work/port").read_text() + "/v1"
    program = "/work/provider"
    if sys.argv[1] == "acp":
        assert os.environ["OPENAI_API_KEY"] == SAMPLE
        config = json.loads(os.environ["OPENCODE_CONFIG_CONTENT"])
        config["providers"] = {"openai": {"settings": {"baseURL": url}}}
        os.environ["OPENCODE_CONFIG_CONTENT"] = json.dumps(config)
        os.execv(program, [program, "acp"])

    child = subprocess.Popen([program, *sys.argv[1:]], stdin=subprocess.PIPE)
    for line in sys.stdin:
        frame = json.loads(line)
        if frame.get("method") == "account/login/start":
            assert frame["params"]["apiKey"] == SAMPLE
        if frame.get("method") in ("thread/start", "thread/resume"):
            frame["params"].setdefault("config", {})["openai_base_url"] = url
        child.stdin.write(json.dumps(frame).encode() + b"\n")
        child.stdin.flush()
    child.stdin.close()
    sys.exit(child.wait(10))


def events(first_agent):
    item_id = "msg_" + uuid.uuid4().hex
    msg = dict(id=item_id, type="message", role="assistant", status="in_progress", content=[])
    part = dict(type="output_text", text="", annotations=[], logprobs=[])
    done = dict(part, text=TEXT)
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
            name = "exec_command"
            arguments = dict(cmd=COMMAND, workdir="/work", login=False)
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
    for chunk in ("local fixture ", "response"):
        yield "response.output_text.delta", dict(**index, delta=chunk, logprobs=[])
    yield "response.output_text.done", dict(**index, text=TEXT, logprobs=[])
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
        request = json.loads(self.rfile.read(size))
        first_agent = self.server.agent if not self.server.requests else None
        self.server.requests.append((request["model"], request["input"]))
        if self.server.failure:
            status, kind, code = self.server.failure
            body = json.dumps(dict(error=dict(message=PRIVATE, type=kind, code=code))).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for n, (kind, fields) in enumerate(events(first_agent)):
            data = json.dumps(dict(type=kind, sequence_number=n, **fields))
            self.wfile.write(f"event: {kind}\ndata: {data}\n\n".encode())
            self.wfile.flush()


@contextlib.contextmanager
def server(agent, password):
    args = [
        "/server",
        "serve",
        "--profile",
        PROFILE,
        "--passphrase-stdin",
        "--print-token",
        "--" + agent,
        "/driver",
        "--provider-network",
    ]
    process = subprocess.Popen(args, env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        process.stdin.write(password)
        process.stdin.close()
        ready = json.loads(process.stdout.readline())
        url = urlsplit(ready["url"])
        assert url.hostname == "127.0.0.1"
        headers = {"Authorization": "Bearer " + ready["token"], "Content-Type": "application/json"}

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
    finally:
        process.terminate()
        status = process.wait(15)
        assert status == 0


def wait_for_turn(call, receipt, allow_command=False):
    deadline = time.monotonic() + 50
    approved = False
    while time.monotonic() < deadline:
        snapshot = call("thread.read", threadId=receipt["threadId"])
        if snapshot["pending"]:
            (prompt,) = snapshot["pending"]
            assert allow_command and not approved
            assert prompt["scope"] == "once" and prompt["turnId"] == receipt["turnId"]
            action = prompt["action"]
            assert action["kind"] == "command" and action["cwd"] == "/work"
            assert action["command"] == COMMAND
            call(
                "approval.respond",
                **receipt,
                approvalId=prompt["approvalId"],
                decision="allowOnce",
            )
            approved = True
        elif snapshot["thread"]["status"] != "running":
            assert snapshot["turns"][-1]["turnId"] == receipt["turnId"]
            assert approved == allow_command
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
    # requests only after the endpoint recovers and Lil Code restarts.
    backend.failure = None
    count = len(backend.requests)
    with server(backend.agent, password) as call:
        params = dict(requestId=uuid.uuid4().hex, **failed, expectedHeadTurnId=failed["turnId"])
        retry = call("turn.retry", **params)
        assert retry == call("turn.retry", **params)
        assert retry["threadId"] != thread
        after = wait_for_turn(call, retry)
        assert after["thread"]["status"] == "completed"
        assert after["items"][-1]["text"] == TEXT
        assert call("thread.read", threadId=thread)["turns"] == before["turns"]
    assert len(backend.requests) == count + 1
    model, items = backend.requests[-1]
    assert model == MODEL and json.dumps(items).count(prompt) == 1
    return retry["threadId"]


def check(agent):
    isolated()
    password = secrets.token_urlsafe(32).encode() + b"\n"
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Backend) as backend:
        backend.requests = []
        backend.agent = agent
        backend.failure = None
        Path("/work/port").write_text(str(backend.server_port))
        threading.Thread(target=backend.serve_forever, daemon=True).start()
        for n in (1, 2):
            with server(agent, password) as call:
                if n == 1:
                    project = call("project.register", path="/work", trusted=True)
                    account = call("account.save", name="Fixture", agent=agent, credential=SAMPLE)
                    model = MODEL if agent == "codex" else "openai/" + MODEL
                    receipt = call(
                        "thread.start",
                        projectId=project["projectId"],
                        agent=agent,
                        access="edit",
                        accountId=account["accountId"],
                        model=model,
                        prompt="First sample",
                    )
                    thread = receipt["threadId"]
                else:
                    receipt = call("turn.start", threadId=thread, prompt="Second sample")
                snapshot = wait_for_turn(call, receipt, allow_command=agent == "opencode" and n == 1)
                assert snapshot["thread"]["status"] == "completed", snapshot["turns"][-1]["error"]
                assert [i["text"] for i in snapshot["items"] if i["role"] == "assistant"] == [TEXT] * n
                results = [i["text"] for i in snapshot["items"] if i["role"] == "tool"]
                assert (
                    sum(text.endswith("\nfixture_tool") for text in results) == 1
                ), "Missing or split tool output"
        assert [m for m, _ in backend.requests] == [MODEL] * 3, "Unexpected model or extra request"
        first, result, follow_up = (items for _, items in backend.requests)
        assert "First sample" in json.dumps(first)
        outputs = [i["output"] for i in result if i.get("type") == "function_call_output"]
        assert len(outputs) == 1 and outputs[0].strip().endswith("fixture_tool")
        assert TEXT in json.dumps(follow_up) and "Second sample" in json.dumps(follow_up)
        for failure, expected in [
            ((401, "invalid_request_error", "invalid_api_key"), "reauth_required"),
            ((429, "insufficient_quota", "insufficient_quota"), "usage_limit"),
        ]:
            thread = check_recovery(backend, password, thread, failure, expected)
        backend.shutdown()
    for path in PROFILE.rglob("*"):
        if not path.is_symlink() and path.is_file():
            assert SAMPLE.encode() not in path.read_bytes(), "Synthetic credential written to disk"
    print(
        f"{agent} passed command, output, approval policy, streaming, restart, resume, "
        "sign-in, quota, retry and credential checks"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--codex", type=Path)
    parser.add_argument("--opencode", type=Path)
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0 or not (args.codex or args.opencode):
        parser.error("Run as a regular Linux user with --codex or --opencode")
    for agent in ("codex", "opencode"):
        path = getattr(args, agent)
        if not path:
            continue
        # An outer namespace guards the entire test, including the local fixture.
        # The actual Lil Code worker still gets its own nested sandbox.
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
        for directory in ("/bin", "/lib", "/lib64", "/usr", "/etc/ld.so.cache"):
            cmd.extend(["--ro-bind-try", directory, directory])
        cmd.extend(
            [
                "--ro-bind",
                args.binary.resolve(strict=True),
                "/server",
                "--ro-bind",
                path.resolve(strict=True),
                "/work/provider",
                "--ro-bind",
                Path(__file__).resolve(),
                "/driver",
                "--chdir",
                "/work",
                "/driver",
                "check",
                agent,
            ]
        )
        subprocess.run(cmd, env={"PATH": "/usr/bin:/bin"}, timeout=340, check=True)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[0] == "/driver" and sys.argv[1:2] == ["check"]:
        check(sys.argv[2])
    elif sys.argv[0] == "/driver" and sys.argv[1:2] in (["app-server"], ["acp"]):
        bridge()
    else:
        main()
