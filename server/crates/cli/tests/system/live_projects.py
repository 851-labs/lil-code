"""Opt-in subscription QA through a packaged helper. Never log provider output."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
from pathlib import Path
import runpy
import secrets
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

managed = runpy.run_path(str(Path(__file__).with_name("managed.py")))
request = runpy.run_path(str(Path(__file__).with_name("live.py")))["request"]
COMMAND = "node --test demo.test.mjs"
PROMPT = (
    "Use the project tools in sequence. First read_file demo.txt, then use write_file "
    "with its returned version to replace the entire file with the word fixed followed by "
    "one newline. After the write is approved, use run_command with exactly "
    "'node --test demo.test.mjs'. No other commands, files, or tools. "
    "Finish with a short confirmation if the tests pass."
)


class Failure(Exception):
    """Diagnostics must never contain account, project or provider data."""


def require(ok, message):
    if not ok:
        raise Failure(message)


def git(root, *args):
    return subprocess.run(
        ["/usr/bin/git", "-c", "core.hooksPath=/dev/null", *args], cwd=root, check=True,
        env={"PATH": "/usr/bin:/bin", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"},
        capture_output=True, timeout=10,
    ).stdout


def repository(root, before):
    root.mkdir(mode=0o700)
    (root / "demo.txt").write_text(before)
    fixture = Path(__file__).parents[1] / "fixtures" / "demo.test.mjs"
    (root / "demo.test.mjs").write_bytes(fixture.read_bytes())
    git(root, "init", "-q", "--template=", "--initial-branch=main")
    git(root, "add", "--", "demo.txt", "demo.test.mjs")
    git(root, "-c", "user.name=Fixture", "-c", "user.email=qa@example.invalid", "commit", "-qm", "base")


def check_preview(approval, receipt, agent, folder, original, step):
    require(approval["scope"] == "once" and approval["agent"] == agent
            and approval["cwd"] == folder and approval["turnId"] == receipt["turnId"]
            and approval["threadId"] == receipt["threadId"], "wrong approval context")
    if step == "test":
        expected = dict(kind="command", cwd=folder, isolatedCopy=True, network=False, command=COMMAND)
    else:
        path, before, after = {
            "edit": ("demo.txt", original, "fixed\n"),
            "deny": ("denied.txt", None, "test"),
            "interrupt": ("interrupted.txt", None, "test"),
        }[step]
        change = dict(type="diff", path=path, oldText=before, newText=after)
        expected = dict(kind="fileChange", cwd=folder, changes=[change])
    # Python equality alone cannot distinguish JSON true from 1.
    require(json.dumps(approval["action"], sort_keys=True) == json.dumps(expected, sort_keys=True),
            "unexpected approval preview")


def check_completed(turn, expected="completed"):
    if turn["status"] != expected:
        code = turn.get("error")
        if code not in ("reauth_required", "usage_limit", "rate_limited", "timeout",
                        "worker_failed", "sandbox_unavailable", "model_unavailable"):
            code = "unexpected terminal status"
        raise Failure("provider turn " + code)


def check_review(view, patch, original):
    prefix = f"Test command\n{COMMAND}\n"
    commands = [item["text"] for item in view["items"]
                if item["role"] == "tool" and item["text"].startswith(prefix)]
    require(len(commands) == 1, "expected one test command")
    result = json.loads(commands[0][len(prefix):])
    require(result["isolatedCopy"] is True and result["network"] is False
            and result["writesPersist"] is False, "unexpected command isolation")
    require(type(result["exitCode"]) is int and result["exitCode"] == 0
            and "the approved change is visible" in result["stdout"]
            and "test output stays in the scratch copy" in result["stdout"], "missing passing test result")
    require(any(i["role"] == "assistant" and i["text"].strip() for i in view["items"]), "missing reply")
    change, = patch["files"]
    require(patch["available"] and not patch["preexisting"] and not patch.get("omitted")
            and change["path"] == "demo.txt" and not change["truncated"]
            and "-" + original + "+fixed\n" in change["patch"], "saved review mismatch")


class Project:
    def __init__(self, stack, binary, agent, executable):
        self.agent = agent
        temp = stack.enter_context(tempfile.TemporaryDirectory(prefix="lil-project-"))
        self.base = Path(temp).resolve()
        self.folder = self.base / "sample"
        self.before = "initial-" + agent + "\n"
        repository(self.folder, self.before)
        (self.base / "outside").write_text("out of scope")
        self.session = (binary, self.base, secrets.token_urlsafe(32).encode(),
                        ["--provider-network", "--" + agent, executable])

    def connect(self, stack):
        self.call, self.url = stack.enter_context(managed["instance"](*self.session))
        hello = self.call("server.hello")
        if hasattr(self, "device"):
            require(hello["deviceId"] == self.device, "device changed on restart")
        else:
            self.device = hello["deviceId"]
        require(self.agent + "SubscriptionProjects" in hello["capabilities"], "unsupported helper")

    def prepare(self, stack):
        call = self.call
        self.project = call("project.register", requestId="register", trusted=True,
                            path=str(self.folder))["projectId"]
        self.account = call("account.save", requestId="save", name="QA", agent=self.agent)["accountId"]
        account = call("account.bind", requestId="bind", accountId=self.account, connected=True)
        require(account["credentialStatus"] == "localLogin", "native subscription required")
        info = call("agent.inspect", agent=self.agent, accountId=self.account)
        require(info["ready"] and info["status"] == "ready", "subscription unavailable")
        self.reject_path(self.project, "../outside")
        grant = call("client.issue", requestId="reader", projectId=self.project, scopes=["read"])
        stack.callback(call, "client.revoke", requestId="revoke", clientId=grant["clientId"])
        self.reader = grant["token"]
        current = request(urlsplit(self.url), self.reader, "client.current", {})
        require(current["scopes"] == ["read"] and current["projectId"] == self.project,
                "unexpected reader grant")
        print(self.agent, "native sign-in and checkout boundary passed", flush=True)

    def reject_path(self, project, path):
        try:
            self.call("file.read", projectId=project, path=path)
        except managed["Rejected"] as error:
            require(error.code in ("invalid_params", "forbidden", "not_found"), "unexpected boundary error")
            return
        raise Failure("unauthorized file read")

    def check_isolation(self, other):
        require(self.device != other.device and self.url != other.url, "shared service")
        require(self.account != other.account and self.project != other.project, "shared records")
        self.reject_path(other.project, "demo.txt")
        require(len(self.call("project.list")["projects"]) == 1, "unexpected project count")
        require(len(self.call("account.list")["accounts"]) == 1, "unexpected account count")
        try:
            request(urlsplit(other.url), self.reader, "client.current", {})
        except RuntimeError as error:
            require(str(error) == "client.current returned unauthorized", "unexpected reader rejection")
        else:
            raise Failure("other profile accepted the reader token")

    def exercise(self):
        self.start = dict(requestId="start", agent=self.agent, accountId=self.account,
                          projectId=self.project, access="edit", subscriptionMode="project", prompt=PROMPT)
        self.receipt = self.call("thread.start", **self.start)
        print(self.agent, "project turn started", flush=True)
        view = self.wait(self.receipt, ["edit", "test"])
        self.review(view)
        self.refusal("deny", "denied.txt")
        self.refusal("interrupt", "interrupted.txt")
        self.finished = True

    def wait(self, receipt, steps):
        active = True
        try:
            if steps[0] == "edit":
                require(self.call("thread.start", **self.start) == receipt, "duplicate start")
            deadline = time.monotonic() + 150
            seen = set()
            while time.monotonic() < deadline:
                view = request(urlsplit(self.url), self.reader, "thread.read",
                               {"threadId": receipt["threadId"]})
                turn = view["turns"][-1]
                require(turn["turnId"] == receipt["turnId"], "wrong turn")
                if turn["status"] not in ("running", "waiting", "stopping"):
                    active = False
                    expected = "interrupted" if steps[0] == "interrupt" else "completed"
                    check_completed(turn, expected)
                    require(len(seen) == len(steps) and not view["pending"], "wrong approval count")
                    return view
                if view["pending"]:
                    approval, = view["pending"]
                    if approval["approvalId"] not in seen:
                        require(len(seen) < len(steps), "extra approval")
                        self.decide(receipt, approval, steps[len(seen)])
                        seen.add(approval["approvalId"])
                time.sleep(0.25)
            raise Failure("turn deadline")
        finally:
            if active:
                self.call("turn.cancel", **receipt, requestId="cancel-" + steps[0])

    def decide(self, receipt, approval, step):
        folder = str(self.folder)
        check_preview(approval, receipt, self.agent, folder, self.before, step)
        expected_text = self.before if step == "edit" else "fixed\n"
        require((self.folder / "demo.txt").read_bytes() == expected_text.encode(), "unexpected file preimage")
        require(git(self.folder, "status", "--porcelain") == (b"" if step == "edit" else b" M demo.txt\n"),
                "unexpected changes before approval")
        if step == "interrupt":
            # Only remove the temporary local binding. Never log out of the CLI.
            self.withdrawn = approval["approvalId"]
            self.call("account.bind", requestId="unbind", accountId=self.account, connected=False)
            return
        decision = "deny" if step == "deny" else "allowOnce"
        args = dict(receipt, approvalId=approval["approvalId"], requestId="answer-" + step, decision=decision)
        answer = self.call("approval.respond", **args)
        require(answer["ok"] and self.call("approval.respond", **args) == answer, "decision replay failed")
        print(self.agent, step, "decision accepted and deduplicated", flush=True)

    def refusal(self, step, path):
        prompt = (f"Use create_file once to propose a new file {path} with exactly the four letters "
                  "test and no newline. Do nothing else. If declined, stop and acknowledge the denial.")
        receipt = self.call("turn.start", requestId=step, threadId=self.receipt["threadId"], prompt=prompt)
        view = self.wait(receipt, [step])
        if step == "interrupt":
            try:
                self.call("approval.respond", **receipt, requestId="late", approvalId=self.withdrawn,
                          decision="deny")
            except managed["Rejected"] as error:
                require(error.code == "stale_approval", "unexpected late decision error")
            else:
                raise Failure("withdrawn approval still accepted a decision")
        else:
            require(any(i["turnId"] == receipt["turnId"] and i["role"] == "tool"
                        and "Operation declined" in i["text"] for i in view["items"]), "missing denial")
        require(not (self.folder / path).exists(), "unapproved file created")
        require(git(self.folder, "status", "--porcelain") == b" M demo.txt\n", "unexpected changes")
        print(self.agent, step, "left project unchanged", flush=True)

    def review(self, view):
        thread = view["thread"]
        require(thread["agent"] == self.agent and thread["accountId"] == self.account
                and thread["access"] == "edit" and thread["path"] == str(self.folder), "wrong checkout")
        require((self.folder / "demo.txt").read_bytes() == b"fixed\n", "edit mismatch")
        require((self.base / "outside").read_text() == "out of scope", "outside file changed")
        require(git(self.folder, "status", "--porcelain") == b" M demo.txt\n", "unexpected Git status")
        patch = request(urlsplit(self.url), self.reader, "changes.diff", self.receipt)
        check_review(view, patch, self.before)
        self.patch = patch
        print(self.agent, "edit, offline Node tests and saved review passed", flush=True)

    def reopen(self, stack):
        self.connect(stack)
        require(self.call("changes.diff", **self.receipt) == self.patch, "review changed on restart")
        require(self.call("thread.start", **self.start) == self.receipt, "receipt changed")
        require(len(self.call("thread.list")["threads"]) == 1, "unexpected thread on restart")
        view = self.call("thread.read", threadId=self.receipt["threadId"])
        require([t["status"] for t in view["turns"]] == ["completed", "completed", "interrupted"],
                "unexpected turn history after restart")
        require(not view["pending"] and not (self.folder / "interrupted.txt").exists(),
                "interrupted approval survived restart")
        print(self.agent, "restart and saved review passed", flush=True)


def check(binary, agents):
    with ExitStack() as temp:
        projects = [Project(temp, binary, name, path) for name, path in agents]
        with ExitStack() as services:
            for project in projects:
                project.connect(services)
                project.prepare(services)
            if len(projects) == 2:
                projects[0].check_isolation(projects[1])
                projects[1].check_isolation(projects[0])
                print("Separate service instances, reader grants, projects and accounts verified", flush=True)
            with ThreadPoolExecutor(max_workers=len(projects)) as pool:
                jobs = [(p, pool.submit(p.exercise)) for p in projects]
                failed = False
                for p, job in jobs:
                    try:
                        job.result()
                    except Exception as error:
                        report(p.agent, error)
                        failed = True
        with ExitStack() as restarted:
            for project in projects:
                if getattr(project, "finished", False):
                    project.reopen(restarted)
        return not failed


def report(label, error):
    if isinstance(error, Failure):
        print(label, str(error), flush=True)
    elif isinstance(error, managed["Rejected"]):
        print(label, "API rejection", error.code, flush=True)
    else:
        print(label, type(error).__name__, "at", error.__traceback__.tb_lineno, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--codex", type=Path)
    parser.add_argument("--claude", type=Path)
    parser.add_argument("--allow-inference", action="store_true", required=True)
    args = parser.parse_args()
    try:
        agents = [(n, p.resolve(strict=True)) for n, p in (("codex", args.codex), ("claude", args.claude)) if p]
        require(agents, "specify a native CLI")
        return 0 if check(args.binary.resolve(strict=True), agents) else 1
    except Exception as error:
        report("service", error)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
