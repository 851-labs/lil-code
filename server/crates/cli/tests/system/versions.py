"""Opt-in v1 compatibility check with trusted local builds and temporary profiles.

The current CLI discovers and reuses each earlier server during a fake approval.
After a clean stop it reopens a disposable schema 1 copy offline and retries
the original requests.
A separate fixture models an additive entry in a future discovery catalog.
"""

import argparse
from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, HTTPServer
from itertools import combinations
import json
from pathlib import Path
import runpy
import secrets
import select
import shutil
import subprocess
import sys
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit


FIRST = "50882560"
PRE_STEER = "7f48b8cc"
OLDER = "5662e7ba"


@contextmanager
def isolated_server(executable, profile, passphrase, *, offline=False):
    command = [executable, "serve", "--profile", profile, "--passphrase-stdin", "--print-token"]
    command.extend(["--offline"] if offline else ["--peer-bind", "127.0.0.1:0"])
    with subprocess.Popen(
        command, env={}, cwd=profile.parent, stdin=subprocess.PIPE, stdout=subprocess.PIPE
    ) as child:
        try:
            child.stdin.write(passphrase + b"\n")
            child.stdin.close()
            if not select.select([child.stdout], [], [], 30)[0]:
                raise RuntimeError("Isolated server startup timed out")
            ready = json.loads(child.stdout.readline())
            endpoint = urlsplit(ready["url"])
            assert endpoint.scheme == "http" and endpoint.hostname == "127.0.0.1" and endpoint.port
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


def commands(client, url, owner):
    def call(method, token=owner, reject=None, **params):
        return api(client, url, token, "call", method, "-", reject=reject, body=params)

    return call


def wait(call, receipt, status):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        state = call("thread.read", threadId=receipt["threadId"])
        if state["thread"]["status"] == status:
            assert len(state["turns"]) == 1
            turn = state["turns"][0]
            assert turn["turnId"] == receipt["turnId"] and turn["status"] == status
            return state
        time.sleep(0.05)
    raise RuntimeError(f"Fake turn never reached {status}")


def external_reuse(binary, url, reader, device, other_device):
    """Use only a scoped grant and a private stdin pipe. No managed instance."""
    assert other_device and device != other_device
    connection = dict(url=url, token=reader, deviceId=device)
    expected = dict(state="external", version=1, deviceId=device, url=url)
    wrong_device = dict(connection, deviceId=other_device)
    bad_bearer = dict(connection, token=secrets.token_urlsafe(32))
    with tempfile.TemporaryDirectory() as home:
        for action in ("discover", "ensure"):
            for request, valid in ((wrong_device, False), (bad_bearer, False), (connection, True)):
                result = subprocess.run(
                    [binary, "service", action, "--external"],
                    env={"HOME": home, "XDG_RUNTIME_DIR": home},
                    cwd=home,
                    input=json.dumps(request).encode(),
                    capture_output=True,
                    timeout=20,
                )
                for token in (reader, request["token"]):
                    assert token.encode() not in result.stdout + result.stderr
                if valid:
                    assert result.returncode == 0, action
                    assert json.loads(result.stdout) == expected, action
                else:
                    assert result.returncode > 0, action
            assert not any(Path(home).iterdir()), "External reuse wrote local service state"


def seed(call, project, methods, fields, while_waiting=None):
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
    ask = dict(start, requestId="ask", prompt="ask", access="edit")
    for field, value in (("effort", None), ("attachmentIds", [])):
        if field in fields:
            ask[field] = value
        else:
            call("thread.start", **start, **{field: value}, reject="invalid_params")
    assert not call("thread.list")["threads"]

    # Each command is a new CLI process. A disconnect must not cancel the turn.
    first = call("thread.start", **start)
    assert call("thread.start", **start) == first
    call("thread.start", **dict(start, prompt="changed"), reject="request_conflict")
    done = wait(call, first, "completed")
    assert [item["text"] for item in done["items"]] == ["echo", "echo"]

    second = call("thread.start", **ask)
    waiting = wait(call, second, "waiting")
    pending, = waiting["pending"]
    assert pending["threadId"] == second["threadId"] and pending["turnId"] == second["turnId"]
    assert pending["scope"] == "once" and pending["action"]["kind"] == "demo"
    if while_waiting:
        while_waiting(reader)
        # The same owner session and pending decision must survive every probe.
        assert call("thread.read", threadId=second["threadId"]) == waiting
    deny = dict(**second, requestId="deny", approvalId=pending["approvalId"], decision="deny")
    call("approval.respond", reader, **deny, reject="forbidden")
    reply = call("approval.respond", **deny)
    assert reply["ok"] and call("approval.respond", **deny) == reply
    done = wait(call, second, "completed")
    assert not done["pending"]
    assert [item["text"] for item in done["items"] if item["role"] == "tool"] == ["denied"]

    requests = [
        ("thread.start", start, first),
        ("thread.start", ask, second),
        ("approval.respond", deny, reply),
    ]
    return project_id, reader, requests


def history(call, reader, project_id):
    hello = call("server.hello")
    assert hello["version"] == 1
    projects = call("project.list")["projects"]
    assert len(projects) == 1 and projects[0]["projectId"] == project_id
    threads = call("thread.list", projectId=project_id)["threads"]
    assert len(threads) == 2
    threads.sort(key=lambda thread: thread["threadId"])
    # Reuse the original scoped grant, even across a change of server executable.
    snapshots = [call("thread.read", reader, threadId=t["threadId"]) for t in threads]
    return dict(device=hello["deviceId"], project=projects[0], threads=threads, snapshots=snapshots)


def replay(call, reader, requests):
    for method, params, receipt in requests:
        call(method, reader, **params, reject="forbidden")
        assert call(method, **params) == receipt, method
        if "effort" in params:
            # Explicit null and omission decode alike but have different fingerprints.
            omitted = params.copy()
            del omitted["effort"]
            call(method, **omitted, reject="request_conflict")
        if method == "approval.respond":
            call(method, **dict(params, decision="allowOnce"), reject="request_conflict")


def pair(client, server, revision=None, other_device=None):
    """A historical server is always paired with the current client."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        project = root / "project"
        project.mkdir()
        profile = root / "profile"
        passphrase = secrets.token_urlsafe(32).encode()
        with isolated_server(server, profile, passphrase) as (url, owner):
            call = commands(client, url, owner)
            hello = call("server.hello")
            assert hello["version"] == 1
            catalog = api(client, url, owner, "list", "--json")
            methods = {entry["name"]: entry for entry in catalog["methods"]}
            description = api(client, url, owner, "describe", "thread.start", "--json")
            assert description["method"] == methods["thread.start"]
            fields = description["inputSchema"]["properties"]
            if revision == FIRST:
                assert len(methods) == 27 and "remote.thread.start" not in methods
                assert "effort" not in fields and "attachmentIds" not in fields
            if revision in (FIRST, PRE_STEER):
                assert "turnSteer" not in hello["capabilities"] and "turn.steer" not in methods
                assert "client.current" not in methods
                call("turn.steer", reject="method_not_found")
            else:
                assert "turnSteer" in hello["capabilities"] and "turn.steer" in methods
            assert "future.missing" not in methods
            call("future.missing", reject="method_not_found")
            call("server.hello", token="invalid-fixture", reject="unauthorized")

            def check_reuse(reader):
                external_reuse(client, url, reader, hello["deviceId"], other_device)

            project_id, reader, requests = seed(
                call, project, methods, fields, while_waiting=check_reuse if revision else None
            )
            original = history(call, reader, project_id)
            assert original["device"] == hello["deviceId"]
            assert original["project"]["path"] == str(project) and original["project"]["trusted"]
            starts = {r["threadId"]: r["turnId"] for m, _, r in requests if m == "thread.start"}
            assert {t["threadId"]: t["turnId"] for t in original["threads"]} == starts

        if revision:
            # Copy only after the old process has exited. Never run two active replicas
            # with the same identity or let an older build open a migrated profile.
            copy = shutil.copytree(profile, root / "reopened")
            with isolated_server(client, copy, passphrase, offline=True) as (url, owner):
                call = commands(client, url, owner)
                assert history(call, reader, project_id) == original, "Profile changed on reopen"
                replay(call, reader, requests)
                assert history(call, reader, project_id) == original, "Replay changed history"
        catalog = {(m["name"], m["grant"], m["mutation"]) for m in methods.values()}
        return catalog, hello["deviceId"]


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
    parser.add_argument("--older", type=Path, required=True, help=f"Build from {OLDER}")
    parser.add_argument("--current", type=Path, default=Path("target/debug/lil-code"))
    parser.add_argument("--before-steering", type=Path, help=f"Additional v1 build from {PRE_STEER}")
    parser.add_argument("--first", type=Path, help=f"Original 27-method v1 build from {FIRST}")
    args = parser.parse_args()
    current = args.current.resolve(strict=True)
    versions = [(FIRST, args.first), (PRE_STEER, args.before_steering), (OLDER, args.older)]
    builds = {rev: path.resolve(strict=True) for rev, path in versions if path}
    pairs = combinations([current, *builds.values()], 2)
    if not __debug__ or any(a.samefile(b) for a, b in pairs):
        parser.error("Use distinct builds and enable Python assertions")
    for revision, earlier in builds.items():
        # Reuse a real, distinct device ID for the mismatched identity check.
        current_methods, other_device = pair(earlier, current)
        old_methods, _ = pair(current, earlier, revision, other_device)
        assert old_methods <= current_methods, "Missing method or changed grant or mutation flag"
        print(f"{revision} passed two-way HTTP, external reuse, profile reopen and receipt replay")
        if revision != FIRST:
            device_pair(earlier, current)
            device_pair(current, earlier)
            print(f"{revision} passed in both directions over the device link, including revocation")
    future_catalog(builds[OLDER], current)
    print("Simulated future catalog rejected by earlier typed client and preserved by current CLI")


if __name__ == "__main__":
    main()
