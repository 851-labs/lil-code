"""Opt-in v1 compatibility check with trusted local builds and temporary profiles.

Every CLI process connects only to the server started by this test. A separate
one-response fixture models an additive entry in a future discovery catalog.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import runpy
import secrets
import select
import subprocess
import sys
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit


@contextmanager
def isolated_server(executable, profile):
    command = [executable, "serve", "--profile", profile, "--passphrase-stdin", "--print-token"]
    with subprocess.Popen(command, env={}, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        try:
            child.stdin.write(secrets.token_urlsafe(32).encode() + b"\n")
            child.stdin.close()
            if not select.select([child.stdout], [], [], 30)[0]:
                raise RuntimeError("Isolated server startup timed out")
            ready = json.loads(child.stdout.readline())
            endpoint = urlsplit(ready["url"])
            assert endpoint.hostname == "127.0.0.1" and endpoint.port
            yield ready["url"], ready["token"]
        finally:
            # Own only this child. Never look up a PID or use a machine's service manager.
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(30)
                except subprocess.TimeoutExpired:
                    child.kill()
                    raise
            assert child.returncode == 0


def api(binary, url, token, *arguments, reject=None, body=None):
    result = subprocess.run(
        [binary, "api", *arguments],
        env={"LIL_CODE_URL": url, "LIL_CODE_TOKEN": token},
        input=json.dumps(body).encode() if body is not None else b"",
        capture_output=True,
        timeout=20,
    )
    assert token.encode() not in result.stdout + result.stderr
    if reject is not None:
        assert result.returncode != 0 and reject.encode() in result.stderr, arguments
        return
    assert result.returncode == 0, arguments
    return json.loads(result.stdout)


def pair(client, server, *, before_steering=False):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        project = root / "project"
        project.mkdir()
        with isolated_server(server, root / "profile") as (url, owner):
            def call(method, token=owner, reject=None, **params):
                return api(client, url, token, "call", method, "-", reject=reject, body=params)

            hello = call("server.hello")
            assert hello["version"] == 1
            catalog = api(client, url, owner, "list", "--json")
            methods = {entry["name"]: entry for entry in catalog["methods"]}
            description = api(client, url, owner, "describe", "thread.start", "--json")
            assert description["method"] == methods["thread.start"]
            if before_steering:
                assert "turnSteer" not in hello["capabilities"] and "turn.steer" not in methods
                assert "client.current" not in methods
                call("turn.steer", reject="method_not_found")
            else:
                assert "turnSteer" in hello["capabilities"] and "turn.steer" in methods
            assert "future.missing" not in methods
            call("future.missing", reject="method_not_found")
            call("server.hello", token="invalid-fixture", reject="unauthorized")

            register = dict(requestId="register", path=str(project), trusted=True)
            call("project.register", **register, futureFlag=True, reject="invalid_params")
            assert not call("project.list")["projects"]
            project_id = call("project.register", **register)["projectId"]
            grant = call("client.issue", requestId="grant", scopes=["read"], projectId=project_id)
            reader = grant["token"]
            if "client.current" in methods:
                assert methods["thread.start"]["grant"] not in call("client.current", reader)["scopes"]
            start = dict(requestId="start", projectId=project_id, agent="fake", prompt="echo")
            call("thread.start", reader, reject="forbidden", **start)
            assert not call("thread.list")["threads"]

            # Each command is a new CLI process. A disconnect must not cancel the turn.
            receipt = call("thread.start", **start)
            assert call("thread.start", **start) == receipt
            call("thread.start", **{**start, "prompt": "changed"}, reject="request_conflict")
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                state = call("thread.read", reader, threadId=receipt["threadId"])
                if state["thread"]["status"] == "completed":
                    assert len(state["turns"]) == 1 and state["turns"][0]["turnId"] == receipt["turnId"]
                    return
                time.sleep(0.05)
            raise RuntimeError("Fake turn never finished")


def future_catalog(older, current):
    """A deliberately synthetic response. All real builds speak v1."""
    catalog = {"methods": [], "futureField": "unrecognized by the earlier typed decoder"}

    class Fixture(BaseHTTPRequestHandler):
        def do_POST(self):
            assert self.path == "/v1/api.list"
            assert self.headers["Authorization"] == "Bearer discovery-fixture"
            self.rfile.read(int(self.headers["Content-Length"]))
            data = json.dumps(catalog).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Fixture) as fixture:
        endpoint = f"http://127.0.0.1:{fixture.server_port}"
        thread = Thread(target=fixture.serve_forever)
        thread.start()
        try:
            args = (endpoint, "discovery-fixture", "list", "--json")
            api(older, *args, reject="Invalid local API response")
            assert api(current, *args) == catalog
        finally:
            fixture.shutdown()
            thread.join()


def device_pair(controller_binary, owner_binary):
    """Exercise the actual device link separately from both HTTP clients."""
    script = Path(__file__).with_name("remote_hosts.py")
    remote = runpy.run_path(str(script))

    def peer(binary):
        argv = [sys.executable, "-IB", script, "worker", binary, "127.0.0.1"]
        return remote["Peer"](argv, "127.0.0.1")

    with peer(controller_binary) as controller, peer(owner_binary) as owner:
        folder = remote["start"](owner)
        remote["start"](controller)
        project = owner.change("project.register", path=folder, trusted=True)
        controller.change("device.join", code=owner.change("device.invite")["code"])
        view = controller.until("project.list", lambda result: result["projects"])["projects"][0]
        assert view["projectId"] == project["projectId"] and view["path"] is None

        start = dict(ownerId=owner.identity, requestId="remote", projectId=view["projectId"],
                     agent="fake", prompt="ask")
        receipt = remote["call"](controller, remote["START"], start)
        assert remote["call"](controller, remote["START"], start) == receipt
        approval = remote["live"](controller, owner, receipt)
        answer = dict(
            ownerId=owner.identity,
            approvalId=approval["approvalId"],
            decision="deny",
            threadId=receipt["threadId"],
            turnId=receipt["turnId"],
        )
        assert controller.change(remote["ANSWER"], **answer)["ok"]
        done = remote["snapshot"](owner, receipt, "completed")
        copied = remote["snapshot"](controller, receipt, "completed")
        assert len(done["turns"]) == 1
        assert any(item["text"] == "denied" for item in done["items"])
        assert copied["items"] == done["items"]
        owner.change("device.revoke", deviceId=controller.identity)
        remote["rejected"](controller, remote["START"], start, "forbidden")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--older", type=Path, required=True, help="Build from 5662e7ba")
    parser.add_argument("--current", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--before-steering", type=Path, help="Additional v1 build from 7f48b8cc")
    args = parser.parse_args()
    older, current = args.older.resolve(strict=True), args.current.resolve(strict=True)
    if not __debug__ or older.samefile(current):
        parser.error("Use two distinct builds and enable Python assertions")
    pair(older, current)
    print("Earlier CLI → current server passed")
    pair(current, older)
    print("Current CLI → earlier server passed")
    if args.before_steering:
        early = args.before_steering.resolve(strict=True)
        if early.samefile(older) or early.samefile(current):
            parser.error("Provide a distinct build from before turn.steer")
        pair(current, early, before_steering=True)
        pair(early, current)
        device_pair(early, current)
        device_pair(current, early)
        print("Pre-steering build passed in both directions over HTTP and the device link")
    device_pair(older, current)
    device_pair(current, older)
    print("Mixed device peers passed in both directions, including revocation")
    future_catalog(older, current)
    print("Simulated future catalog rejected by earlier typed client and preserved by current CLI")


if __name__ == "__main__":
    main()
