"""Exercise the interactive CLI using a real outer PTY and an isolated server.

Run python3 crates/cli/tests/system/terminal_cli.py target/debug/lil-code after cargo build.
No server credentials, user shell settings or external network required.
"""

import base64
import contextlib
import fcntl
import http.client
import json
import os
from pathlib import Path
import re
import select
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from urllib.parse import urlsplit
import uuid


BINARY = str(Path(sys.argv[1]).resolve())
WAIT = 12


def file_flags(fd):
    # Darwin changes an internal flag when a TTY is inherited across exec.
    # Compare the configurable flags, including the shared nonblocking bit.
    return fcntl.fcntl(fd, fcntl.F_GETFL) & (os.O_ACCMODE | os.O_APPEND | os.O_NONBLOCK | os.O_ASYNC)


def write_size(fd, rows, columns):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


@contextlib.contextmanager
def host(root):
    process = subprocess.Popen(
        [
            BINARY, "serve", "--profile", str(root / "profile"),
            "--port", "0", "--passphrase-stdin", "--print-token",
        ],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={}, cwd=root,
    )
    try:
        process.stdin.write(b"isolated test server passphrase\n")
        process.stdin.close()
        assert select.select([process.stdout], [], [], WAIT)[0]
        ready = json.loads(process.stdout.readline())
        url = urlsplit(ready["url"])
        assert url.hostname == "127.0.0.1"
        env = {"LIL_CODE_URL": ready["url"], "LIL_CODE_TOKEN": ready["token"]}

        def api(method, **params):
            if method not in ("terminal.list", "terminal.read", "thread.read"):
                params["requestId"] = uuid.uuid4().hex
            headers = {"Content-Type": "application/json", "Authorization": "Bearer " + ready["token"]}
            with contextlib.closing(http.client.HTTPConnection(url.hostname, url.port, timeout=WAIT)) as conn:
                conn.request("POST", "/v1/" + method, json.dumps(params), headers)
                response = conn.getresponse()
                assert response.status == 200, (method, response.status)
                return json.load(response)

        yield env, api
    finally:
        process.terminate()
        try:
            process.wait(timeout=WAIT)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
            raise


class Outer:
    """Keep the slave open after process exit so restoration is observable."""

    def __init__(self, env, *arguments, command="terminal"):
        self.env = env
        self.arguments = (command, *arguments)
        self.output = bytearray()

    def __enter__(self):
        self.master, self.slave = os.openpty()
        write_size(self.slave, 28, 94)
        self.flags = file_flags(self.slave)
        self.settings = termios.tcgetattr(self.slave)
        self.child = subprocess.Popen(
            [BINARY, *self.arguments], env=self.env,
            stdin=self.slave, stdout=self.slave, stderr=self.slave,
            start_new_session=True,
        )
        return self

    def send(self, data):
        assert os.write(self.master, data) == len(data)

    def until(self, marker):
        deadline = time.monotonic() + WAIT
        while marker not in self.output:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([self.master], [], [], min(remaining, 0.1))[0]:
                assert remaining > 0, "Timed out reading PTY"
                assert self.child.poll() is None, "CLI exited unexpectedly"
                continue
            self.output.extend(os.read(self.master, 8192))
            assert len(self.output) < 512 * 1024
            assert self.env["LIL_CODE_TOKEN"].encode() not in self.output

    def interactive(self):
        self.until(b"Ctrl-] to detach")
        assert not termios.tcgetattr(self.slave)[3] & (termios.ISIG | termios.ICANON | termios.ECHO)
        assert self.flags == file_flags(self.slave)

    def finish(self, success=True):
        assert (self.child.wait(timeout=WAIT) == 0) == success
        assert self.settings == termios.tcgetattr(self.slave), "CLI did not restore termios"
        assert self.flags == file_flags(self.slave)

    def __exit__(self, *_):
        if self.child.poll() is None:
            self.child.kill()
            self.child.wait(timeout=WAIT)
        os.close(self.master)
        os.close(self.slave)


def reject_redirects(env, project):
    master, slave = os.openpty()
    other_master, other_slave = os.openpty()
    try:
        for stdin, stdout in [(subprocess.DEVNULL, slave), (slave, subprocess.PIPE), (slave, other_slave)]:
            before = termios.tcgetattr(slave)
            result = subprocess.run(
                [BINARY, "terminal", "open", project],
                stdin=stdin, stdout=stdout, stderr=subprocess.PIPE, env=env, timeout=WAIT,
            )
            assert result.returncode != 0
            assert not result.stdout
            assert env["LIL_CODE_TOKEN"].encode() not in result.stderr
            assert termios.tcgetattr(slave) == before
    finally:
        for fd in (master, slave, other_master, other_slave):
            os.close(fd)


def private_input(env):
    """Explicit stdin can also be a terminal. No key should be echoed."""
    marker = "synthetic-terminal-marker"
    payload = json.dumps({
        "requestId": "private-input", "agent": "codex", "auth": "apiKey",
        "name": "Terminal test", "credential": marker,
    }).encode()
    with Outer(env, "call", "account.save", "-", command="api") as tty:
        tty.until(b"Private JSON")
        deadline = time.monotonic() + WAIT
        while termios.tcgetattr(tty.slave)[3] & termios.ECHO:
            assert time.monotonic() < deadline, "Private prompt did not disable echo"
            time.sleep(0.01)
        tty.send(payload + b"\rprivate-trailing-line\r")
        tty.until(b'"credentialStatus":"apiKey"')
        tty.finish()
        assert marker.encode() not in tty.output
        assert b"private-trailing-line" not in tty.output
        assert not select.select([tty.slave], [], [], 0)[0], "Private input left for the shell"


def exercise(root):
    project_dir = root / "isolated project"
    project_dir.mkdir()
    with host(root) as (env, api):
        project = api("project.register", path=str(project_dir), trusted=True)["projectId"]
        private_input(env)
        reject_redirects(env, project)
        with Outer(env, "attach", "missing") as tty:
            tty.until(b"HTTP 404")
            tty.finish(success=False)
        assert api("terminal.list")["terminals"] == []

        thread = api("thread.start", projectId=project, agent="fake",
                     access="edit", prompt="local test")["threadId"]
        deadline = time.monotonic() + WAIT
        while api("thread.read", threadId=thread)["thread"]["status"] != "completed":
            assert time.monotonic() < deadline, "Fixture thread failed"
            time.sleep(0.03)
        with Outer(env, "open", project, "--thread-id", thread) as tty:
            tty.interactive()
            session, = api("terminal.list")["terminals"]
            assert session["threadId"] == thread
            tid = session["terminalId"]
            assert session["running"] and (session["rows"], session["columns"]) == (28, 94)
            tty.send(b"stty -echo; stty size; printf 'cli-%s\\n' ready\r")
            tty.until(b"cli-ready")
            assert b"28 94" in tty.output
            write_size(tty.slave, 39, 115)
            tty.child.send_signal(signal.SIGWINCH)
            deadline = time.monotonic() + WAIT
            while True:
                session, = api("terminal.list")["terminals"]
                if (session["rows"], session["columns"]) == (39, 115):
                    break
                assert time.monotonic() < deadline, "Window size was not forwarded"
                time.sleep(0.02)
            tty.send(b"stty size; printf 'sent-%s\\n' once; # must-never-echo\r")
            tty.until(b"sent-once")
            assert b"39 115" in tty.output and b"must-never-echo" not in tty.output
            tty.send(b"\x1d")
            tty.until(b"--cursor ")
            tty.finish()
            resume = re.search(rb"terminal attach ([\w-]+) --cursor (\d+)", tty.output)
            assert resume and resume[1].decode() == tid
            cursor = resume[2].decode()

        assert api("terminal.list")["terminals"][0]["running"]
        command = base64.b64encode(b"printf 'after-%s\\n' detach\n").decode()
        api("terminal.input", terminalId=tid, dataBase64=command)
        with Outer(env, "attach", tid, "--cursor", cursor) as tty:
            tty.interactive()
            tty.until(b"after-detach")
            assert b"sent-once" not in tty.output
            tty.send(b"sh -c 'echo running-job; exec sleep 8'\r")
            tty.until(b"running-job")
            tty.send(b"\x03")
            tty.send(b"printf 'still-%s\\n' interactive\r")
            tty.until(b"still-interactive")
            tty.child.terminate()
            tty.finish()
        assert api("terminal.list")["terminals"][0]["running"]

        with Outer(env, "attach", tid) as tty:
            tty.interactive()
            tty.until(b"sent-once")
            tty.send(b"exit 7\r")
            tty.until(b"[Terminal exit 7]")
            tty.finish()
        assert api("terminal.list")["terminals"][0]["exitCode"] == 7
        api("terminal.close", terminalId=tid)

        with Outer(env, "open", project) as tty:
            tty.interactive()
            tid = api("terminal.list")["terminals"][0]["terminalId"]
            api("terminal.close", terminalId=tid)
            tty.until(b"HTTP 404")
            tty.finish(success=False)
        assert api("terminal.list")["terminals"] == []


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="lil-code-terminal-cli-") as temp:
        exercise(Path(temp).resolve())
    print("Nested terminal CLI checks passed.")
