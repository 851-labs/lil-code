"""Test the shared HTTP v1 subset in both directions using disposable profiles.

Restart and replay use the current server only. Earlier profiles must be refused
unchanged. Paired device protocols have a separate Rust handshake test.
"""

import argparse
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, HTTPServer
from itertools import combinations
import json
from pathlib import Path
import secrets
import select
import subprocess
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit


FIRST = "50882560"
PRE_STEER = "7f48b8cc"
OLDER = "5662e7ba"
BEFORE_ACCOUNTS = "a7f16b0"
BEFORE_COMPOSER = "a54c710"
SHARED = {
    "server.hello", "api.list", "api.describe", "project.register", "project.list",
    "client.issue", "thread.start", "thread.list", "thread.read", "approval.respond",
}


def launch(executable, profile):
    # A fresh profile needs to initialize its device identity once. Keep that
    # listener on loopback. Reopens don't need peer networking at all.
    flags = ["--offline"] if profile.exists() else ["--peer-bind", "127.0.0.1:0"]
    return [executable, "serve", "--profile", profile, "--passphrase-stdin", "--print-token", *flags]


def environment(home):
    return {"HOME": str(home), "XDG_RUNTIME_DIR": str(home)}


@contextmanager
def isolated_server(executable, profile, passphrase):
    home = profile.parent / "home"
    home.mkdir(mode=0o700, exist_ok=True)
    with subprocess.Popen(
        launch(executable, profile), env=environment(home), cwd=home,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE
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


def reject_legacy_profile(current, profile, passphrase):
    """Check the whole disposable profile after its original server stops."""
    def fingerprint():
        return {
            p.relative_to(profile): (p.stat().st_mode, sha256(p.read_bytes()).digest() if p.is_file() else None)
            for p in profile.rglob("*")
        }

    before = fingerprint()
    assert Path("state.sqlite") in before
    with tempfile.TemporaryDirectory() as home:
        result = subprocess.run(
            launch(current, profile), env=environment(home), cwd=home,
            input=passphrase + b"\n", capture_output=True, timeout=20,
        )
    assert result.returncode > 0 and not result.stdout, "Current server accepted an earlier profile"
    assert b"earlier data format" in result.stderr, "Unexpected startup error"
    assert fingerprint() == before, "Refusal changed the earlier profile"


def api(binary, url, token, *arguments, reject=None, body=None):
    with tempfile.TemporaryDirectory() as home:
        result = subprocess.run(
            [binary, "api", *arguments], cwd=home,
            # Builds before the rename to Miso read the LIL_CODE names.
            env=dict(environment(home), MISO_URL=url, MISO_TOKEN=token, LIL_CODE_URL=url, LIL_CODE_TOKEN=token),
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
                    env=environment(home),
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
    start = dict(requestId="start", projectId=project_id, agent="fake", access="read", prompt="echo")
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
    messages = done["entries"] if "entries" in done else done["items"]
    assert [item["text"] for item in messages] == ["echo", "echo"]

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
    if "entries" in done:
        assert [e["output"] for e in done["entries"] if e["kind"] == "tool"] == ["denied"]
    else:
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
    # Verify the scoped grant still works after the current server restarts.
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


def http_pair(client, server, revision=None, other_device=None):
    """A revision identifies an earlier HTTP server and a current CLI."""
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
            assert SHARED <= methods.keys(), "Missing shared HTTP method"
            description = api(client, url, owner, "describe", "thread.start", "--json")
            assert description["method"] == methods["thread.start"]
            fields = description["inputSchema"]["properties"]
            assert ("conversationAccess" in hello["capabilities"]) == (revision is None)
            assert ("projectId" in description["inputSchema"]["required"]) == (revision is not None)
            if revision:
                call("thread.start", requestId="no-folder", agent="fake", prompt="echo", reject="invalid_params")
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
            reject_legacy_profile(client, profile, passphrase)
        else:
            with isolated_server(server, profile, passphrase) as (url, owner):
                call = commands(server, url, owner)
                reopened = history(call, reader, project_id)
                for saved, current in zip(original["snapshots"], reopened["snapshots"]):
                    assert current["cursor"] != saved["cursor"]
                    saved["cursor"] = current["cursor"]
                assert reopened == original, "Profile changed on reopen"
                replay(call, reader, requests)
                assert history(call, reader, project_id) == reopened, "Replay changed history"
        catalog = {name: (methods[name]["grant"], methods[name]["mutation"]) for name in SHARED}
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
            if older:
                api(older, *args, reject="Invalid local API response")
            assert api(current, *args) == catalog
        finally:
            fixture.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--older", type=Path, help=f"Strict catalog build from {OLDER}")
    parser.add_argument("--before-accounts", type=Path, help=f"Build before explicit account billing ({BEFORE_ACCOUNTS})")
    parser.add_argument("--before-composer", type=Path, help=f"Build before per-conversation access ({BEFORE_COMPOSER})")
    parser.add_argument("--current", type=Path, default=Path("target/debug/miso"))
    parser.add_argument("--before-steering", type=Path, help=f"Additional v1 build from {PRE_STEER}")
    parser.add_argument("--first", type=Path, help=f"Original 27-method v1 build from {FIRST}")
    args = parser.parse_args()
    current = args.current.resolve(strict=True)
    versions = [(FIRST, args.first), (PRE_STEER, args.before_steering), (OLDER, args.older),
                (BEFORE_ACCOUNTS, args.before_accounts), (BEFORE_COMPOSER, args.before_composer)]
    builds = {rev: path.resolve(strict=True) for rev, path in versions if path}
    if not builds:
        parser.error("Supply at least one earlier build")
    pairs = combinations([current, *builds.values()], 2)
    if not __debug__ or any(a.samefile(b) for a, b in pairs):
        parser.error("Use distinct builds and enable Python assertions")
    for revision, earlier in builds.items():
        # Reuse a real, distinct device ID for the mismatched identity check.
        current_methods, other_device = http_pair(earlier, current)
        old_methods, _ = http_pair(current, earlier, revision, other_device)
        assert old_methods == current_methods, "Changed grant or mutation flag in the shared subset"
        print(f"{revision} passed two-way HTTP and external reuse. Earlier profile refused unchanged. "
              "Current restart and receipt replay passed.")
    future_catalog(builds.get(OLDER), current)
    if OLDER in builds:
        print(f"{OLDER} rejected the simulated future catalog")
    print("Current CLI preserved the simulated future catalog")


if __name__ == "__main__":
    main()
