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
    def __init__(self, stack, binary, agent, executable, composer):
        self.agent = agent
        self.composer = composer
        temp = stack.enter_context(tempfile.TemporaryDirectory(prefix="miso-project-"))
        self.base = Path(temp).resolve()
        self.folder = self.base / "sample"
        self.before = "initial-" + secrets.token_hex(6) + "\n"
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
        require("conversationAccess" in hello["capabilities"], "unsupported helper")

    def connect_account(self):
        call = self.call
        self.account = call("account.save", requestId="save", name="QA", agent=self.agent,
                            auth="subscription")["accountId"]
        account = call("account.bind", requestId="bind", accountId=self.account, connected=True)
        require(account["auth"] == "subscription" and account["credentialStatus"] == "localLogin",
                "native subscription required")
        info = call("agent.inspect", agent=self.agent, accountId=self.account)
        require(info["ready"] and info["status"] == "ready", "subscription unavailable")

    def prepare(self, stack):
        call = self.call
        if self.composer:
            grant = call("client.issue", requestId="chat-reader", accountId=self.account,
                         scopes=["read", "run"])
            stack.callback(call, "client.revoke", requestId="revoke-chat", clientId=grant["clientId"])
            self.chat_reader = grant["token"]
            current = request(urlsplit(self.url), self.chat_reader, "client.current", {})
            require(current["accountId"] == self.account and current["projectId"] is None
                    and set(current["scopes"]) == {"read", "run"}, "unexpected chat grant")
            self.folderless()
        self.project = call("project.register", requestId="register", trusted=True,
                            path=str(self.folder))["projectId"]
        self.reject_path(self.project, "../outside")
        grant = call("client.issue", requestId="reader", projectId=self.project,
                     accountId=self.account, scopes=["read", "run"])
        stack.callback(call, "client.revoke", requestId="revoke", clientId=grant["clientId"])
        self.reader = grant["token"]
        current = request(urlsplit(self.url), self.reader, "client.current", {})
        require(set(current["scopes"]) == {"read", "run"} and current["projectId"] == self.project
                and current["accountId"] == self.account,
                "unexpected reader grant")
        if self.composer:
            self.check_reader_denied(self.chat)
        print(self.agent, "native sign-in and checkout boundary passed", flush=True)

    def check_reader_denied(self, receipt):
        try:
            request(urlsplit(self.url), self.reader, "thread.read", {"threadId": receipt["threadId"]})
        except RuntimeError as error:
            require(str(error) in ("thread.read returned forbidden", "thread.read returned not_found"),
                    "unexpected reader error")
            return
        raise Failure("project reader saw an unrelated thread")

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

    def folderless(self):
        marker = "OK_" + secrets.token_hex(5)
        self.chat = self.call("thread.start", requestId="chat", accountId=self.account,
                              prompt="Reply with exactly " + marker + ". Do not use tools.")
        self.check_reply(self.chat, None, None, marker)
        thread = request(urlsplit(self.url), self.chat_reader, "thread.read",
                         {"threadId": self.chat["threadId"]})["thread"]
        require(thread["projectId"] is None and thread["access"] == "none"
                and thread["accountId"] == self.account, "wrong scoped conversation")
        require(not self.call("project.list")["projects"], "unexpected project created for chat")
        print(self.agent, "connected account and chatted without a project", flush=True)

    def check_reply(self, receipt, project, folder, expected):
        view = self.wait(receipt, (), owner=True)
        thread = view["thread"]
        require(thread["accountId"] == self.account and thread["agent"] == self.agent
                and thread["threadId"] == receipt["threadId"] and thread["projectId"] == project,
                "unexpected conversation or account")
        access = "none" if folder is None else "read"
        require(thread["access"] == view["turns"][-1]["access"] == access and thread["path"] == folder,
                "unexpected file access")
        items = [i for i in view["items"] if i["turnId"] == receipt["turnId"]]
        tools = [i["text"] for i in items if i["role"] == "tool"]
        if folder is None:
            require(not tools, "no-access turn used a tool")
        else:
            require(tools and all(t == "Read demo.txt" for t in tools), "unexpected read-only tools")
        answer = "".join(i["text"] for i in items if i["role"] == "assistant")
        require(answer.strip() == expected, "unexpected reply to the permission check")

    def read(self, project, folder, original, request_id):
        # The random file contents are never part of the prompt.
        receipt = self.call("thread.start", requestId=request_id, accountId=self.account,
                            projectId=project, access="read",
                            prompt="Use read_file on demo.txt once. Reply with just the file contents.")
        self.check_reply(receipt, project, str(folder), original.strip())
        require(not git(folder, "status", "--porcelain"), "read-only turn changed files")
        return receipt

    def reuse_account(self):
        other = self.base / "second"
        marker = "second-" + secrets.token_hex(6) + "\n"
        repository(other, marker)
        project = self.call("project.register", requestId="second", trusted=True,
                            path=str(other))["projectId"]
        require(project != self.project and len(self.call("project.list")["projects"]) == 2,
                "expected two separate projects")
        require(len(self.call("account.list")["accounts"]) == 1, "account was duplicated")
        self.second = self.read(project, other, marker, "read-other")
        self.check_reader_denied(self.second)
        # A fresh value excludes answers copied from the previous turn.
        fresh = "new-" + secrets.token_hex(6) + "\n"
        (other / "demo.txt").write_text(fresh)
        follow = self.call("turn.start", requestId="downgrade", threadId=self.second["threadId"],
                           expectedHeadTurnId=self.second["turnId"], access="none",
                           prompt="Read the current demo.txt if tools are available. "
                           "If no tools are available, reply with exactly NO_ACCESS. Do not guess.")
        require(follow["threadId"] == self.second["threadId"], "downgrade changed thread")
        self.check_reply(follow, project, None, "NO_ACCESS")
        require((other / "demo.txt").read_text() == fresh, "no-access turn changed files")
        print(self.agent, "second project, scoped reader and read-to-none downgrade passed", flush=True)

    def exercise(self):
        if self.composer:
            self.reuse_account()
            first = self.read(self.project, self.folder, self.before, "read-primary")
            visible = request(urlsplit(self.url), self.chat_reader, "thread.list", {})["threads"]
            require([t["threadId"] for t in visible] == [self.chat["threadId"]],
                    "folderless reader could see project work")
            self.method = "turn.start"
            self.start = dict(threadId=first["threadId"], expectedHeadTurnId=first["turnId"])
        else:
            self.method = "thread.start"
            self.start = dict(accountId=self.account, projectId=self.project)
        self.start.update(requestId="start", access="edit", prompt=PROMPT)
        self.receipt = self.call(self.method, **self.start)
        print(self.agent, "project turn started", flush=True)
        view = self.wait(self.receipt, ["edit", "test"])
        self.review(view)
        self.refusal("deny", "denied.txt")
        self.refusal("interrupt", "interrupted.txt")
        self.finished = True

    def wait(self, receipt, steps, *, owner=False):
        active = True
        first = steps[0] if steps else None
        try:
            if first == "edit":
                require(self.call(self.method, **self.start) == receipt, "duplicate start")
                if self.composer:
                    require(receipt["threadId"] == self.start["threadId"], "upgrade changed thread")
            deadline = time.monotonic() + 150
            seen = set()
            while time.monotonic() < deadline:
                params = {"threadId": receipt["threadId"]}
                if owner:
                    view = self.call("thread.read", **params)
                else:
                    view = request(urlsplit(self.url), self.reader, "thread.read", params)
                turn = view["turns"][-1]
                require(turn["turnId"] == receipt["turnId"], "wrong turn")
                if turn["status"] not in ("running", "waiting", "stopping"):
                    active = False
                    expected = "interrupted" if first == "interrupt" else "completed"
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
                self.call("turn.cancel", **receipt, requestId="cancel-" + receipt["turnId"])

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
                and thread["projectId"] == self.project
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
        require(self.call(self.method, **self.start) == self.receipt, "receipt changed")
        threads = self.call("thread.list")["threads"]
        require(len(threads) == (3 if self.composer else 1), "unexpected thread on restart")
        if self.composer:
            by_id = {t["threadId"]: t for t in threads}
            for receipt in (self.chat, self.second):
                thread = by_id[receipt["threadId"]]
                require(thread["access"] == "none" and thread["path"] is None,
                        "permission changed on restart")
            second = self.call("thread.read", threadId=self.second["threadId"])
            require([t["access"] for t in second["turns"]] == ["read", "none"],
                    "downgrade changed earlier permissions")
        view = self.call("thread.read", threadId=self.receipt["threadId"])
        accesses = (["read"] if self.composer else []) + ["edit"] * 3
        require([t["access"] for t in view["turns"]] == accesses, "unexpected permission history")
        require([t["status"] for t in view["turns"]] == ["completed"] * (len(accesses) - 1) + ["interrupted"],
                "unexpected turn history after restart")
        require(not view["pending"] and not (self.folder / "interrupted.txt").exists(),
                "interrupted approval survived restart")
        print(self.agent, "restart and saved review passed", flush=True)


def check(binary, agents, composer=False):
    with ExitStack() as temp:
        projects = [Project(temp, binary, name, path, composer) for name, path in agents]
        with ExitStack() as services:
            # Confirm every requested subscription before starting any live turns.
            for project in projects:
                project.connect(services)
                project.connect_account()
            for project in projects:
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
    parser.add_argument("--composer", action="store_true",
                        help="Check folderless chat, two projects and access changes (seven turns per provider)")
    parser.add_argument("--allow-inference", action="store_true", required=True)
    args = parser.parse_args()
    try:
        agents = [(n, p.resolve(strict=True)) for n, p in (("codex", args.codex), ("claude", args.claude)) if p]
        require(agents, "specify a native CLI")
        return 0 if check(args.binary.resolve(strict=True), agents, args.composer) else 1
    except Exception as error:
        report("service", error)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
