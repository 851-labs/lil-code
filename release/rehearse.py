"""Rehearse two ad hoc Lil Code packages in a private, temporary installation."""

import argparse
import base64
from contextlib import contextmanager
import json
from pathlib import Path
import secrets
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit

import appcast
import bundle
import notary
from bundle import APP, CLIENT, HELPER, require

FEED = "https://preview.invalid/appcast.xml"
DOWNLOADS = "https://preview.invalid/downloads/"


def environment(home):
    return {
        "HOME": str(home), "CFFIXED_USER_HOME": str(home), "TMPDIR": str(home),
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
    }


def wait_for(read, ready, reason):
    deadline = time.monotonic() + 15
    while True:
        result = read()
        if ready(result):
            return result
        require(time.monotonic() < deadline, reason)
        time.sleep(0.05)


class Service:
    """A separate helper process for every command. Only stdin carries credentials."""

    def __init__(self, binary, home):
        self.binary = binary
        self.home = home
        self.control = {"controlKey": secrets.token_urlsafe(32)}

    def run(self, action, *args, private=None, body=None, rejection=None):
        payload = b"" if private is None else json.dumps(private).encode() + b"\n"
        if body is not None:
            payload += json.dumps(body).encode()
        result = subprocess.run(
            [self.binary, "service", action, "--profile", self.home / "profile", *args],
            cwd=self.home, env=environment(self.home), capture_output=True, input=payload, timeout=30,
        )
        # A failed CLI can return user input. Never forward its raw diagnostics.
        if rejection is not None:
            require(result.returncode > 0 and rejection in result.stderr,
                    "Missing expected refusal from service " + action)
            return
        require(result.returncode == 0, "Failed service " + action)
        return json.loads(result.stdout)

    def call(self, method, rejection=None, **params):
        return self.run("api", "--instance", self.instance, "call", method, "-",
                        private=self.control, body=params, rejection=rejection)

    def reconnect(self):
        current = self.run("discover")
        require(current == self.ready, "Server identity or endpoint changed")
        attached = self.run("ensure", private=self.control)
        require(attached == dict(current, started=False), "Expected reuse of this exact instance")
        hello = self.call("server.hello")
        require(hello["deviceId"] == current["deviceId"] and hello["version"] == current["version"] == 1,
                "The managed instance and API disagree")

    def refuse_stop(self):
        self.run("stop", "--instance", self.instance, private=self.control, rejection=b"Service busy")
        self.reconnect()

    def cleanup_work(self):
        # Only called on a failed rehearsal, against our original private instance.
        for terminal in self.call("terminal.list")["terminals"]:
            self.call("terminal.close", requestId=secrets.token_hex(12), terminalId=terminal["terminalId"])
        for thread in self.call("thread.list")["threads"]:
            if thread["status"] in ("running", "waiting"):
                self.call("turn.cancel", requestId=secrets.token_hex(12),
                          turnId=thread["turnId"], threadId=thread["threadId"])

    @contextmanager
    def running(self, password):
        require(self.run("discover")["state"] == "vacant", "Refusing an occupied profile")
        try:
            launch = self.run("ensure", "--peer-bind", "127.0.0.1:0",
                              private=dict(self.control, passphrase=password))
        except BaseException:
            # A detached helper can survive a lost startup response. Authenticate
            # without a passphrase before cleaning up. Never launch a replacement.
            state = wait_for(lambda: self.run("discover"), lambda r: r["state"] != "starting",
                             "Helper launch remained uncertain")
            if state["state"] == "ready":
                attached = self.run("ensure", private=self.control)
                if attached == dict(state, started=False):
                    self.instance = state["instanceId"]
                    self.shutdown()
            raise
        require(launch.pop("started") is True, "Refusing to manage a pre-existing process")
        self.ready = launch
        self.instance = launch["instanceId"]
        try:
            endpoint = urlsplit(launch["url"])
            require(endpoint.scheme == "http" and endpoint.hostname == "127.0.0.1" and endpoint.port,
                    "Expected a loopback service")
            self.reconnect()
            yield self
        except BaseException:
            if self.run("discover").get("instanceId") == self.instance:
                try:
                    self.cleanup_work()
                finally:
                    self.shutdown()
            raise
        self.shutdown()

    def shutdown(self):
        # An old handle must never signal or replace a different instance.
        stopped = self.run("stop", "--instance", self.instance, private=self.control)
        require(stopped["state"] == "stopped", "Helper did not confirm shutdown")
        wait_for(lambda: self.run("discover"), lambda r: r["state"] == "vacant",
                 "Profile is still locked after stop")


def thread(service, receipt, status):
    def ready(state):
        require(state["thread"]["turnId"] == receipt["turnId"] and len(state["turns"]) == 1,
                "Expected exactly one turn with the original identity")
        if state["thread"]["status"] != status:
            return False
        return status != "running" or any(i["text"] == "waiting" for i in state["items"])

    return wait_for(lambda: service.call("thread.read", threadId=receipt["threadId"]),
                    ready, "Turn never became " + status)


def exercise(service, project):
    """Record the exact requests and receipts that may need a safe retry after reconnect."""
    requests = []

    def change(method, **params):
        receipt = service.call(method, **params)
        requests.append((method, params, receipt))
        return receipt

    project_id = change("project.register", requestId="register", path=str(project), trusted=True)["projectId"]
    start = dict(requestId="run", projectId=project_id, agent="fake", prompt="wait")
    active = change("thread.start", **start)
    partial = thread(service, active, "running")
    service.refuse_stop()
    require(service.call("thread.start", **start) == active, "Lost running turn receipt")
    service.call("thread.start", **dict(start, prompt="changed"), rejection=b"request_conflict")
    require(thread(service, active, "running") == partial, "Reconnect changed the active turn")
    change("turn.cancel", requestId="cancel", **active)
    cancelled = thread(service, active, "cancelled")
    require(any(i["text"] == "waiting" for i in cancelled["items"]), "Lost partial reply")

    ask = change("thread.start", requestId="ask", projectId=project_id, agent="fake",
                 access="edit", prompt="ask")
    waiting = thread(service, ask, "waiting")
    pending, = waiting["pending"]
    require(pending["action"]["kind"] == "demo", "Expected a simulated approval")
    service.refuse_stop()
    require(thread(service, ask, "waiting") == waiting, "Lost pending approval on reconnect")
    change("approval.respond", requestId="deny", approvalId=pending["approvalId"], decision="deny", **ask)
    done = thread(service, ask, "completed")
    require(not done["pending"] and [i["text"] for i in done["items"] if i["role"] == "tool"] == ["denied"],
            "Expected one denial")

    terminal = service.call("terminal.open", requestId="shell", projectId=project_id)["terminalId"]
    service.refuse_stop()
    # Split the marker so an echo of the input cannot satisfy the output check.
    data = base64.b64encode(b"printf 'rehearsal-%s\\n' alive\n").decode()
    service.call("terminal.input", requestId="print", terminalId=terminal, dataBase64=data)
    wait_for(lambda: service.call("terminal.read", terminalId=terminal),
             lambda r: r["terminal"]["running"] and b"rehearsal-alive" in base64.b64decode(r["dataBase64"]),
             "The shell stopped responding after reconnect")
    service.call("terminal.close", requestId="close", terminalId=terminal)
    return requests


def history(service):
    require(not service.call("terminal.list")["terminals"], "Unexpected live shell")
    projects = service.call("project.list")["projects"]
    threads = service.call("thread.list")["threads"]
    require(len(projects) == 1 and len(threads) == 2, "Unexpected project or thread count")
    snapshots = {t["threadId"]: service.call("thread.read", threadId=t["threadId"]) for t in threads}
    return projects, snapshots


def restore(service, previous, saved, requests):
    require(service.instance != previous["instanceId"] and service.ready["deviceId"] == previous["deviceId"],
            "Upgrade did not preserve the device on a fresh instance")
    service.run("stop", "--instance", previous["instanceId"], private=service.control,
                rejection=b"instance changed")
    service.reconnect()
    require(history(service) == saved, "Project or transcript changed during the upgrade")
    for method, params, receipt in requests:
        require(service.call(method, **params) == receipt, "Lost the original " + method + " receipt")
    require(history(service) == saved, "Retry changed the restored history")


def validate_pair(first, second):
    for package in (first, second):
        require(package["feedURL"] is None and package["publicEDKey"] is None,
                "Supply unconfigured ad hoc builds only")
    require(first["previousBuild"] == 0 and second["previousBuild"] == first["build"]
            and 0 < first["build"] < second["build"], "Expected a new, increasing two-build feed")


def copy_app(source, destination):
    destination.parent.mkdir(parents=True, exist_ok=True)
    bundle.copy_bundle(source, destination)


def prepare(root, package, original, public_key):
    app = root / "volume" / APP
    copy_app(package / APP, app)
    bundle.configure_updates(app, FEED, public_key)
    bundle.sign(app)
    metadata = bundle.verify(app)
    for field in ("version", "build", "previousBuild", "revision", "appUUID", "helperUUID"):
        require(metadata[field] == original[field], "Unexpected change to " + field)
    folder = root / "download"
    folder.mkdir()
    image = folder / f'Lil-Code-{metadata["version"]}-{metadata["build"]}-arm64.dmg'
    notary.create_dmg(app.parent, image)
    manifest = dict(metadata, diskImage=image.name, diskImageSHA256=bundle.sha256(image))
    (folder / "manifest.json").write_text(json.dumps(manifest))
    return image, metadata


def check_sparkle(root, sparkle_bin, seed, public_key, candidate, damaged):
    """Prove Sparkle itself accepts the signed files and rejects the modified bytes."""
    tool = root / "sign_update"
    shutil.copyfile(sparkle_bin / tool.name, tool)
    require(bundle.sha256(tool) == appcast.SIGN_UPDATE_SHA256, "Unexpected Sparkle verifier")
    tool.chmod(0o700)
    feed = candidate.parent / "candidate.xml"
    options = argparse.Namespace(public_key=public_key, feed_url=FEED, download_prefix=DOWNLOADS)
    update = appcast.verify_feed(feed.read_bytes(), options)

    def verify(*args):
        return subprocess.run([tool, "--ed-key-file", "-", "--verify", *args],
                              input=seed.encode() + b"\n", capture_output=True,
                              env=environment(root), cwd=root, timeout=30)

    require(verify(feed).returncode == 0 and verify(candidate, update.signature).returncode == 0,
            "Sparkle rejected the signed feed or intact image")
    rejected = verify(damaged, update.signature)
    require(rejected.returncode > 0 and b"failed to pass signing verification" in rejected.stdout,
            "Expected Sparkle to reject the damaged image signature")


def stage(root, image, sparkle_bin, seed, public_key, previous):
    """Use exactly the staged CLI path, including its download-before-feed check."""
    tool = Path(__file__).resolve().with_name("appcast.py")
    shared = ["--public-key", public_key, "--feed-url", FEED, "--download-prefix", DOWNLOADS]

    def run(action, *args, data=b""):
        return subprocess.run(
            [sys.executable, "-B", tool, action, *shared, *args], input=data, capture_output=True,
            cwd=root, env=environment(root), timeout=180,
        )

    staged = root / "stage"
    history_args = ["--previous", previous] if previous else ["--first"]
    require(run("stage", "--package", image.parent, "--sparkle-bin", sparkle_bin, "--output", staged,
                "--rehearsal", *history_args, data=seed.encode() + b"\n").returncode == 0,
            "Failed to stage the local signed feed")
    candidate = staged / image.name
    handoff = ["--stage", staged, "--rehearsal-download"]
    if previous:
        before = previous.read_bytes()
        damaged = root / "damaged" / image.name
        damaged.parent.mkdir()
        shutil.copyfile(candidate, damaged)
        with damaged.open("r+b") as stream:
            byte = stream.read(1)[0]
            stream.seek(0)
            stream.write(bytes([byte ^ 1]))
        check_sparkle(root, sparkle_bin, seed, public_key, candidate, damaged)
        rejected = root / "rejected"
        failure = run("handoff", *handoff, damaged, "--output", rejected)
        require(failure.returncode > 0 and b"SHA-256" in failure.stderr
                and not (rejected / "appcast.xml").exists() and previous.read_bytes() == before,
                "Expected a digest mismatch with the previous feed preserved")
    output = root / "verified"
    require(run("handoff", *handoff, candidate, "--output", output).returncode == 0
            and (output / "appcast.xml").is_file(), "Failed to verify the intact download")
    return candidate, output / "appcast.xml"


def install(home, image, expected):
    """Only install beneath this rehearsal's TemporaryDirectory."""
    installed = home / "Applications" / APP
    incoming = home / "incoming" / APP
    with notary.mounted(image) as volume:
        copy_app(volume / APP, incoming)
    require(bundle.verify(incoming) == expected, "Unexpected app in the verified download")
    installed.parent.mkdir(exist_ok=True)
    if installed.exists():
        installed.rename(home / "previous.app")
    incoming.rename(installed)
    require(bundle.verify(installed) == expected, "Installed app differs from the staged app")
    # --review uses an unordered AppKit window and a mock conversation. Exercise
    # the actual helper separately so the distinction stays explicit.
    review = home / f'review-{expected["build"]}'
    review.mkdir()
    policy = """(version 1)(allow default)
        (deny network-outbound (remote ip "*:*"))
        (deny file-write* (subpath (param "REAL_HOME")))"""
    result = subprocess.run(
        ["/usr/bin/sandbox-exec", "-D", f"REAL_HOME={Path.home().resolve()}", "-p", policy,
         installed / CLIENT, "--review"], cwd=review, env=environment(home),
        capture_output=True, timeout=120,
    )
    require(result.returncode == 0 and (review / ".build/review/compact-draft.png").is_file(),
            "Offscreen app review failed")
    print(f'Installed {expected["version"]} ({expected["build"]}) at {expected["revision"]}')
    return installed / HELPER


def rehearse(first, second, sparkle_bin):
    a, b = bundle.verify_package(first), bundle.verify_package(second)
    validate_pair(a, b)
    with tempfile.TemporaryDirectory(prefix="lil-code-rehearse-", dir="/tmp") as directory:
        home = Path(directory).resolve()
        seed, key = appcast.test_keys()
        password = secrets.token_urlsafe(32)
        project = home / "Workspace"
        project.mkdir()

        first_image, first_meta = prepare(home / "first", first, a, key)
        second_image, second_meta = prepare(home / "second", second, b, key)
        source, feed = stage(home / "first", first_image, sparkle_bin, seed, key, None)
        old = Service(install(home, source, first_meta), home)
        with old.running(password):
            # Check the candidate before asking the first helper to stop.
            update, _ = stage(home / "second", second_image, sparkle_bin, seed, key, feed)
            old.reconnect()
            requests = exercise(old, project)
            saved = history(old)
        print("Passed busy refusals, reconnect, cancellation, denial and live terminal checks")
        new = Service(install(home, update, second_meta), home)
        with new.running(password):
            restore(new, old.ready, saved, requests)
    print("Rejected a damaged download. Restored the device, project, history and safe retries.")
    print("App launches were offscreen. Clean-Mac installation and interactive Sparkle checks remain.")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--first", type=Path, required=True, help="Original ad hoc package")
    parser.add_argument("--second", type=Path, required=True, help="Next ad hoc package")
    parser.add_argument("--sparkle-bin", type=Path, required=True, help="Official Sparkle tools directory")
    args = parser.parse_args()
    rehearse(args.first, args.second, args.sparkle_bin.resolve(strict=True))


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, lambda *_: sys.exit("Rehearsal interrupted"))
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.SubprocessError) as error:
        sys.exit(f"Rehearsal failed: {error}")
