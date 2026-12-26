"""Opt-in subscription checks without a project. Send only generated text."""

import argparse
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import time
from urllib.parse import urlencode, urlsplit

instance = runpy.run_path(str(Path(__file__).with_name("managed.py")))["instance"]


@contextmanager
def server(binary, agent, executable, path, password, *, peer_bind=None, managed=False):
    # The CLI must be able to find the current OS user's native login. The
    # worker owns its own private home. Never pass provider tokens in the env.
    environment = {name: os.environ[name] for name in ("HOME", "TMPDIR", "PATH", "USER", "LANG") if name in os.environ}
    flags = ["--provider-network", "--" + agent, executable]
    if peer_bind is not None:
        flags.extend(['--peer-bind', peer_bind + ':0'])
    with service(binary, path, password, flags, environment, managed=managed) as (call, event, _):
        yield call, event


def request(endpoint, token, method, params):
    headers = {"Authorization": "Bearer " + token, "Content-Type": "application/json"}
    conn = http.client.HTTPConnection(endpoint.hostname, endpoint.port, timeout=40)
    try:
        conn.request("POST", "/v1/" + method, json.dumps(params).encode(), headers)
        response = conn.getresponse()
        body = json.load(response)
        if response.status != 200:
            raise RuntimeError(method + " returned " + body["error"]["code"])
        return body
    finally:
        conn.close()


@contextmanager
def events(endpoint, token):
    connection = http.client.HTTPConnection(endpoint.hostname, endpoint.port, timeout=100)
    try:
        view = request(endpoint, token, "workspace.read", {})
        query = urlencode({"after": view["cursor"]})
        connection.request("GET", "/v1/events?" + query, headers={"Authorization": "Bearer " + token})
        stream = connection.getresponse()
        if stream.status != 200 or not stream.readline().startswith(b":"):
            raise RuntimeError("change stream did not open")

        def read_event():
            # Wait for a complete group before reading state again.
            for line in stream:
                if line.startswith(b"id:"):
                    return line[3:].strip()
                if line.strip() == b"event: reset":
                    raise RuntimeError("unexpected gap in change stream")
            raise RuntimeError("change stream disconnected")

        yield read_event
    finally:
        connection.close()


@contextmanager
def service(binary, path, password, flags=(), environment=None, *, managed=False):
    """Keep the owner token inside the loopback client, including for MCP checks."""
    if managed:
        with instance(binary, path, password, flags) as (owner, url):
            endpoint = urlsplit(url)
            grant = owner("client.issue", requestId=secrets.token_hex(16), scopes=["read"])
            try:
                def call(method, **params):
                    if method == "thread.read":
                        return request(endpoint, grant["token"], method, params)
                    return owner(method, **params)

                current = request(endpoint, grant["token"], "client.current", {})
                if current["scopes"] != ["read"] or current["clientId"] != grant["clientId"]:
                    raise RuntimeError("unexpected reader permissions")
                with events(endpoint, grant["token"]) as read_event:
                    yield call, read_event, url
            finally:
                owner("client.revoke", requestId=secrets.token_hex(16), clientId=grant["clientId"])
        return
    args = [
        binary, "serve", "--profile", path / "profile", "--passphrase-stdin", "--print-token", *flags,
    ]
    process = subprocess.Popen(args, env=environment or {}, cwd=path, stdin=subprocess.PIPE,
                               stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    try:
        process.stdin.write(password + b"\n")
        process.stdin.close()
        start = json.loads(process.stdout.readline())
        endpoint = urlsplit(start["url"])
        if endpoint.hostname != "127.0.0.1":
            raise RuntimeError("expected a loopback service")

        def call(method, **params):
            return request(endpoint, start["token"], method, params)

        with events(endpoint, start["token"]) as read_event:
            yield call, read_event, start["url"]
    finally:
        if process.poll() is None:
            process.terminate()
        try:
            process.wait(40)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def wait_for_reply(call, event, receipt, expected):
    limit = time.monotonic() + 100
    while time.monotonic() < limit:
        event()
        result = call("thread.read", threadId=receipt["threadId"], limit=1)
        turn = result["turns"][-1]
        if turn["turnId"] != receipt["turnId"]:
            raise RuntimeError("unexpected concurrent turn")
        if result["pending"] or any(i["kind"] == "tool" for i in result["entries"]):
            raise RuntimeError("text-only thread requested a tool")
        if expected is None and turn["status"] in ("stopping", "cancelled"):
            if turn["status"] == "cancelled":
                return
            continue
        if turn["status"] == "completed":
            actual = "".join(i["text"] for i in result["entries"] if i.get("role") == "assistant")
            if actual.strip() != expected:
                raise RuntimeError("reply did not match the generated text")
            return
        if turn["status"] != "running":
            raise RuntimeError("turn " + turn["status"] + " " + str(turn["error"]))
    raise RuntimeError("timed out waiting for provider")


def check(binary, agent, executable, model, inspect_only, *, managed=False):
    password = secrets.token_urlsafe(32).encode()
    text = "OK_" + secrets.token_hex(4)
    with tempfile.TemporaryDirectory(prefix="miso-live-") as directory:
        root = Path(directory).resolve()
        with server(binary, agent, executable, root, password, managed=managed) as (call, event):
            if call("account.list")["accounts"] or call("project.list")["projects"]:
                raise RuntimeError("expected a clean test profile")
            account = call("account.save", requestId="save", agent=agent, name="Local test",
                           auth="subscription")
            aid = account["accountId"]
            bound = call("account.bind", requestId="bind", accountId=aid, connected=True)
            if bound["auth"] != "subscription" or bound["credentialStatus"] != "localLogin":
                raise RuntimeError("no local binding")
            info = call("agent.inspect", accountId=aid, agent=agent)
            print(agent, "version", info.get("version"), "readiness", info["status"],
                  "models", len(info["models"]), "quota windows", len(info["limits"]),
                  "usage available", "usage" in info, flush=True)
            if not info["ready"] or info["status"] != "ready":
                raise RuntimeError("native sign-in unavailable")
            if managed and not inspect_only:
                for key, value in (("defaultAgent", agent), ("defaultAccountId", aid), ("defaultModel", model)):
                    call("preferences.set", key=key, value=value, requestId="set-" + key)
        with server(binary, agent, executable, root, password, managed=managed) as (call, event):
            if inspect_only:
                # Returning users choose an existing account. There is no
                # save, rebind, login prompt, project requirement or model turn.
                accounts = call("account.list")["accounts"]
                if len(accounts) != 1 or accounts[0] != bound:
                    raise RuntimeError("binding changed during restart")
                info = call("agent.inspect", accountId=aid, agent=agent)
                if not info["ready"] or info["status"] != "ready":
                    raise RuntimeError("returning sign-in unavailable")
                if call("project.list")["projects"] or call("thread.list")["threads"]:
                    raise RuntimeError("inspection created project or conversation data")
                call("account.bind", requestId="detach", accountId=aid, connected=False)
                stale = call("agent.inspect", agent=agent, accountId=aid)
                if stale["ready"] or stale["status"] != "reauthenticationRequired":
                    raise RuntimeError("a disconnected login still reports ready")
                print(agent, "restart and disconnect checks passed without a turn", flush=True)
                return
            data = dict(requestId="first",
                        prompt="Respond with exactly " + text + ". No tools or other text.")
            if not managed:
                data.update(accountId=aid, model=model)
            receipt = call("thread.start", **data)
            if call("thread.start", **data) != receipt:
                raise RuntimeError("request was not deduplicated")
            wait_for_reply(call, event, receipt, text)
            selected = call("thread.read", threadId=receipt["threadId"])["thread"]
            if selected["agent"] != agent or selected["accountId"] != aid:
                raise RuntimeError("unexpected provider or account")
            if selected["projectId"] is not None or selected["path"] is not None or selected["access"] != "none":
                raise RuntimeError("unexpected project access")
            print(agent, "folderless turn and duplicate receipt passed", flush=True)
        with server(binary, agent, executable, root, password, managed=managed) as (call, event):
            if call("thread.start", **data) != receipt:
                raise RuntimeError("restart lost the original request identity")
            follow = call("turn.start", threadId=receipt["threadId"], requestId="second",
                          prompt="Repeat your previous answer and append _TWO. No other text or tools.")
            wait_for_reply(call, event, follow, text + "_TWO")
            last = call("turn.start", threadId=receipt["threadId"], requestId="last",
                        prompt="Respond with just OK. Do not use tools.")
            call("turn.cancel", requestId="stop", threadId=last["threadId"], turnId=last["turnId"])
            wait_for_reply(call, event, last, None)
            call("account.bind", requestId="detach", accountId=aid, connected=False)
            if managed:
                try:
                    call("thread.start", **dict(data, requestId="disconnected"))
                except RuntimeError as error:
                    if str(error) != "thread.start returned reauth_required":
                        raise
                else:
                    raise RuntimeError("disconnected default account silently started a turn")
            print(agent, "restart, follow-up, stop and disconnect passed", flush=True)
        if any(p.name in ("auth.json", ".credentials.json") for p in (root / "profile").rglob("*")):
            raise RuntimeError("provider login reference retained")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/debug/miso"))
    parser.add_argument("--agent", choices=("codex", "claude"), required=True)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--model")
    parser.add_argument("--managed", action="store_true", help="Launch detached and reconnect through service ensure")
    choice = parser.add_mutually_exclusive_group(required=True)
    choice.add_argument("--allow-inference", action="store_true")
    choice.add_argument("--inspect-only", action="store_true", help="Probe local sign-in without a turn")
    args = parser.parse_args()
    check(args.binary.resolve(strict=True), args.agent, args.executable.resolve(strict=True),
          args.model, args.inspect_only, managed=args.managed)


if __name__ == "__main__":
    main()
