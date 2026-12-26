"""Exercise two trusted helper builds in disposable Mac app bundles and a private profile."""

import argparse
from base64 import b64decode, b64encode
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, suppress
import filecmp
import json
from pathlib import Path
import runpy
import secrets
import shutil
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from uuid import uuid4


HERE = Path(__file__).resolve().parent
HTTP = runpy.run_path(str(HERE / "live.py"))
wait = runpy.run_path(str(HERE / "versions.py"))["wait"]
HELPER = Path("Contents/Helpers/miso")


class Busy(RuntimeError):
    """The server declined the stop while work is still finishing."""


def stage(bundle, binary):
    helper = bundle / HELPER
    helper.parent.mkdir(parents=True)
    shutil.copy(binary, helper)


def simultaneous(action):
    with ThreadPoolExecutor(max_workers=3) as pool:
        calls = [pool.submit(action) for _ in range(3)]
        return [call.result() for call in calls]


class App:
    """Only the controller gets the private key and the database passphrase."""

    def __init__(self, root):
        self.root = root
        self.bundle = root / "Applications/Miso.app"
        self.profile = root / "Library/Application Support/Miso/Local Server/profile"
        self.env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(root), "TMPDIR": str(root)}
        self.auth = dict(controlKey=secrets.token_urlsafe(32))
        self.launch = dict(self.auth, passphrase=secrets.token_urlsafe(32))

    def service(self, action, *args, auth=None, body=None, reject=None):
        # Resolve a new helper on every invocation, including after replacement.
        helper = (self.bundle / HELPER).resolve(strict=True)
        data = b"".join(json.dumps(value).encode() + b"\n" for value in (auth, body)
                        if value is not None)
        result = subprocess.run(
            [helper, "service", action, "--profile", self.profile, *args],
            cwd="/", env=self.env, input=data, capture_output=True, timeout=30,
        )
        for secret in {**self.launch, **(auth or {})}.values():
            assert secret.encode() not in result.stdout + result.stderr
        if reject:
            assert result.returncode > 0 and reject.encode() in result.stderr, action
            assert not result.stdout
            return
        if result.returncode:
            if action == "stop" and b"Service busy" in result.stderr:
                raise Busy()
            raise RuntimeError("service " + action + " failed")
        return json.loads(result.stdout)

    @contextmanager
    def running(self):
        assert self.service("discover") == {"state": "vacant"}
        self.service("ensure", auth=self.auth, reject="passphrase")
        reports = simultaneous(lambda: self.service("ensure", auth=self.launch))
        started, = [report for report in reports if report["started"]]
        self.instance = started["instanceId"]
        try:
            self.ready = self.service("discover")
            assert self.ready["state"] == "ready" and self.ready["version"] == 1
            for report in reports:
                assert report == dict(self.ready, started=report is started)
            self.endpoint = urlsplit(self.ready["url"])
            assert self.endpoint.scheme == "http" and self.endpoint.hostname == "127.0.0.1"
            yield
        finally:
            # Never stop a replacement or signal a PID, including on a failed check.
            deadline = time.monotonic() + 10
            while True:
                try:
                    result = self.service("stop", "--instance", self.instance, auth=self.auth)
                    break
                except Busy:
                    if time.monotonic() >= deadline:
                        raise
                    time.sleep(0.1)
            assert result == {"state": "stopped"}
            deadline = time.monotonic() + 5
            while self.service("discover")["state"] != "vacant":
                if time.monotonic() >= deadline:
                    raise RuntimeError("profile lock still held")
                time.sleep(0.05)

    def owner(self, method, **params):
        return self.service("api", "--instance", self.instance, "call", method, "-",
                            auth=self.auth, body=params)

    def project(self, name):
        path = self.root / name
        path.mkdir()
        return self.owner("project.register", requestId=name, path=str(path),
                          trusted=True)["projectId"]

    def busy(self):
        self.service("stop", "--instance", self.instance, auth=self.auth, reject="Service busy")

    def replace(self, update):
        retired = self.bundle.rename(self.root / "Retired.app")
        update.rename(self.bundle)
        shutil.rmtree(retired)

    def reconnect(self, reader):
        assert self.service("discover") == self.ready
        for report in simultaneous(lambda: self.service("ensure", auth=self.auth)):
            assert report == dict(self.ready, started=False)
        # A scoped HTTP credential is never proof of process ownership.
        self.service("ensure", auth={"controlKey": reader["token"]}, reject="authentication failed")
        self.service("stop", "--instance", self.instance,
                     auth={"controlKey": secrets.token_urlsafe(32)}, reject="authentication failed")
        self.service("stop", "--instance", str(uuid4()), auth=self.auth, reject="instance changed")
        assert self.service("discover") == self.ready


def connect(app, reader, project):
    def call(method, **params):
        return HTTP["request"](app.endpoint, reader["token"], method, params)

    hello = call("server.hello")
    assert hello["version"] == 1 and hello["deviceId"] == app.ready["deviceId"]
    methods = {entry["name"] for entry in call("api.list")["methods"]}
    assert {"client.current", "project.list", "thread.list", "thread.read"} <= methods
    grant = call("client.current")
    assert grant["clientId"] == reader["clientId"] and grant["scopes"] == ["read"]
    assert grant["projectId"] == project
    assert [p["projectId"] for p in call("project.list")["projects"]] == [project]
    return call


def rejected(call, method, code, **params):
    try:
        call(method, **params)
    except RuntimeError as error:
        assert str(error) == method + " returned " + code
    else:
        raise AssertionError("unexpected access to " + method)


def exercise_work(app, project, shell_project, reader, *, replacement):
    call = connect(app, reader, project)
    request = dict(requestId="ask", projectId=project, agent="fake", access="edit", prompt="ask")
    rejected(call, "thread.start", "forbidden", **request)
    active = pending = terminal = None
    try:
        with HTTP["events"](app.endpoint, reader["token"]) as event:
            active = app.owner("thread.start", requestId="run", projectId=project,
                               agent="fake", access="read", prompt="wait")
            assert event(), "missing group cursor"
            wait(call, active, "running")
            app.busy()
            pending = app.owner("thread.start", **request)
            approval, = wait(call, pending, "waiting")["pending"]
            terminal = app.owner("terminal.open", requestId="open",
                                 projectId=shell_project)["terminalId"]
            app.busy()

        # Closing the client must leave the host running. An out-of-band
        # replacement also removes the old helper while that host is busy.
        if replacement:
            app.replace(replacement)
        app.reconnect(reader)
        call = connect(app, reader, project)
        # A project picker needs to list all projects. Issuing it a separate
        # grant must leave the original reader scoped to one project.
        picker = app.owner("client.issue", requestId="picker", scopes=["read"])
        projects = HTTP["request"](app.endpoint, picker["token"], "project.list", {})
        assert {p["projectId"] for p in projects["projects"]} == {project, shell_project}
        app.owner("client.revoke", requestId="close-picker", clientId=picker["clientId"])
        with HTTP["events"](app.endpoint, reader["token"]) as event:
            assert {t["threadId"] for t in call("thread.list")["threads"]} == {
                active["threadId"], pending["threadId"]
            }
            assert wait(call, pending, "waiting")["pending"] == [approval]
            wait(call, active, "running")
            app.busy()
            app.owner("turn.cancel", requestId="cancel", **active)
            assert event(), "missing group cursor"
            wait(call, active, "cancelled")
            active = None
            app.busy()
            decision = dict(requestId="deny", **pending, decision="deny",
                            approvalId=approval["approvalId"])
            rejected(call, "approval.respond", "forbidden", **decision)
            reply = app.owner("approval.respond", **decision)
            done = wait(call, pending, "completed")
            assert not done["pending"] and reply["ok"]
            receipt, pending = pending, None

        command = b64encode(b"printf '%s%s\\n' miso- survived\n").decode()
        app.owner("terminal.input", requestId="send", terminalId=terminal, dataBase64=command)
        deadline = time.monotonic() + 5
        while True:
            frame = app.owner("terminal.read", terminalId=terminal, cursor=0)
            assert frame["terminal"]["running"]
            if b"miso-survived" in b64decode(frame["dataBase64"]).splitlines():
                break
            if time.monotonic() > deadline:
                raise RuntimeError("no output from surviving terminal")
            time.sleep(0.05)
        app.busy()
        return request, receipt, done
    finally:
        for turn in (active, pending):
            if turn:
                with suppress(RuntimeError):
                    app.owner("turn.cancel", requestId=str(uuid4()), **turn)
        if terminal:
            app.owner("terminal.close", requestId="close", terminalId=terminal)


def check(root, older, current, *, planned):
    app = App(root)
    update = root / "Update/Miso.app"
    stage(app.bundle, older)
    stage(update, current)
    with app.running():
        original = app.ready
        project = app.project("visible")
        shell_project = app.project("private")
        issue = dict(requestId="reader", scopes=["read"], projectId=project)
        reader = app.owner("client.issue", **issue)
        request, receipt, done = exercise_work(app, project, shell_project, reader,
                                               replacement=None if planned else update)
        # Revalidate the saved identity before requesting the atomic idle stop.
        assert app.service("discover") == original

    if planned:
        # An approved install waits for a confirmed stop before changing any files.
        app.replace(update)

    with app.running():
        assert app.ready["deviceId"] == original["deviceId"]
        assert app.instance != original["instanceId"]
        app.service("stop", "--instance", original["instanceId"], auth=app.auth,
                    reject="instance changed")
        app.service("api", "--instance", original["instanceId"], "call", "client.issue", "-",
                    auth=app.auth, body=issue, reject="instance changed")
        call = connect(app, reader, project)
        assert app.owner("client.issue", **issue) == reader
        assert app.owner("thread.start", **request) == receipt
        reopened = wait(call, receipt, "completed")
        assert reopened.pop("cursor") != done.pop("cursor", None)
        assert reopened == done
        app.owner("client.revoke", requestId="revoke", clientId=reader["clientId"])
        assert app.owner("client.issue", **issue) == reader
        rejected(call, "project.list", "unauthorized")
    print("Planned install" if planned else "Unexpected replacement",
          "preserved work, history and scoped access, rejected stale control and revoked credentials")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--older", type=Path, required=True)
    parser.add_argument("--current", type=Path, default=Path("target/debug/miso"))
    args = parser.parse_args()
    if not __debug__ or filecmp.cmp(args.older, args.current, shallow=False):
        parser.error("Use two distinct trusted helper builds with Python assertions enabled")
    for planned in (True, False):
        with tempfile.TemporaryDirectory(prefix="miso-upgrade-") as home:
            check(Path(home).resolve(), args.older, args.current, planned=planned)
