"""Paired scripted Codex test. Run from server/ with a debug build, Git and Node.
Uses separate loopback profiles by default. Provide a host and two
private addresses to run both directions over SSH or a local Lima instance.
"""

import json
from pathlib import Path
import runpy
import shlex
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace

remote = SimpleNamespace(**runpy.run_path(str(Path(__file__).with_name("remote_hosts.py"))))
MARKER = "fixture-lease"
BASELINE = "original fixture contents\n"


def init_checkout(root):
    # Never let Git discover a surrounding repository, user config or hooks.
    project = root / "project"
    project.mkdir(mode=0o700)
    home = root / "git-home"
    home.mkdir(mode=0o700)
    env = {
        "HOME": str(home), "XDG_CONFIG_HOME": str(home), "PATH": "/usr/bin:/bin", "LC_ALL": "C",
        "GIT_DIR": str(project / ".git"), "GIT_WORK_TREE": str(project),
        "GIT_CEILING_DIRECTORIES": str(root), "GIT_CONFIG_GLOBAL": "/dev/null",
        "GIT_CONFIG_NOSYSTEM": "1", "GIT_ATTR_NOSYSTEM": "1",
        "GIT_TERMINAL_PROMPT": "0", "GIT_ALLOW_PROTOCOL": "",
    }

    def git(*args):
        subprocess.run(
            ["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "-c", "user.name=Test fixture",
             "-c", "user.email=fixture@example.invalid", *args],
            cwd=project, env=env, stdin=subprocess.DEVNULL, check=True, timeout=10,
        )

    git("init", "--quiet", "--template=", "--initial-branch=main")
    (project / MARKER).write_text(BASELINE, encoding="utf-8")
    git("add", "--", MARKER)
    git("commit", "--quiet", "--no-verify", "--no-gpg-sign", "-m", "Fixture baseline")
    return project


def worker(binary, address, fixture):
    # Every worker owns its own disposable checkout. Only the owner gets the
    # unmodified scripted executable. Provider networking stays disabled.
    with tempfile.TemporaryDirectory(prefix="remote-agent-", dir=remote.helpers["scratch"]()) as tmp:
        root = Path(tmp)
        tempfile.tempdir = tmp
        project = init_checkout(root)
        provider = []
        if fixture != "-":
            source = Path(fixture)
            if source.name != "codex.mjs" or "Scripted Codex v2 peer" not in source.read_text():
                raise RuntimeError("Expected the scripted Codex test fixture")
            script = root / "codex.mjs"
            shutil.copyfile(source, script)
            script.chmod(0o700)
            provider = ["--codex", str(script)]
        # hosts.worker keeps the passphrase and bearer token on the server's
        # host. This private launcher adds the fixture to its fixed serve flags.
        launcher = root / "serve"
        launcher.write_text(
            "#!/bin/sh\nexport HOME=" + shlex.quote(tmp) + "\nexec "
            + shlex.quote(binary) + ' "$@" ' + shlex.join(provider) + "\n"
        )
        launcher.chmod(0o700)
        print(json.dumps(str(project)), flush=True)
        remote.helpers["worker"](str(launcher), address)


def codex_enabled(peer):
    agents = peer.call("agent.list")["agents"]
    return next(agent["available"] for agent in agents if agent["agent"] == "codex")


def replicated(owner, controller, receipt, status):
    result = remote.snapshot(owner, receipt, status)
    copy = remote.snapshot(controller, receipt, status)
    assert result["thread"]["ownerId"] == copy["thread"]["ownerId"] == owner.identity
    assert copy["thread"]["path"] is None
    assert result["entries"] == copy["entries"] and result["turns"] == copy["turns"]
    assert "sample-codex-thread" not in json.dumps(copy)
    return result


def approve(owner, controller, receipt, kind):
    waiting = remote.snapshot(owner, receipt, "waiting")
    query = dict(threadId=receipt["threadId"], ownerId=owner.identity)
    pending, = remote.call(controller, remote.LIST, query)["pending"]
    assert pending == waiting["pending"][0] and pending["action"]["kind"] == kind
    if kind == "command":
        assert pending["action"]["command"] == "printf 'sample tests passed'"
    else:
        change, = pending["action"]["changes"]
        assert change["path"] == MARKER and change["oldText"] == BASELINE and not change["newText"]
    assert controller.change(remote.ANSWER, **query, turnId=receipt["turnId"],
                             approvalId=pending["approvalId"], decision="allowOnce")["ok"]


def scenario(owner, controller):
    owner_path = remote.start(owner)
    controller_path = remote.start(controller)
    assert owner.identity != controller.identity
    assert codex_enabled(owner) and not codex_enabled(controller)
    controller.change("device.join", code=owner.change("device.invite")["code"])
    project = owner.change("project.register", path=owner_path, trusted=True)
    project_id = project["projectId"]
    local = controller.until("project.list", lambda p: p["projects"])["projects"][0]
    assert local["projectId"] == project_id and local["path"] is None and not local["trusted"]
    controller.change("project.bind", projectId=project_id, path=controller_path, trusted=True)

    # Create both after pairing, on the controller with no installed adapter.
    # hosts.Peer also rejects a response containing the synthetic key.
    missing = controller.change("account.save", name="No key", agent="codex", auth="apiKey")
    account = controller.change("account.save", name="Scripted", agent="codex", auth="apiKey",
                                credential="synthetic-peer-check")
    assert account["credentialStatus"] == "apiKey"
    owner.until("account.list", lambda result: all(a in result["accounts"] for a in (missing, account)))
    start = dict(ownerId=owner.identity, requestId="scripted", projectId=project_id,
                 accountId=account["accountId"], access="edit", prompt="paired-command")
    remote.rejected(controller, remote.START, dict(start, requestId="empty", accountId=missing["accountId"]),
                    "reauth_required")
    first = remote.call(controller, remote.START, start)
    assert first == remote.call(controller, remote.START, start)
    approve(owner, controller, first, "command")
    done = replicated(owner, controller, first, "completed")
    assert done["thread"]["path"] == owner_path
    assert done["thread"]["accountId"] == account["accountId"]
    assert done["thread"]["agent"] == "codex"
    command, = [item for item in done["entries"] if item["kind"] == "tool"]
    assert command["call"] == dict(type="command", command="printf 'sample tests passed'", exitCode=0)
    assert command["output"] == "sample tests passed" and command["state"] == "completed"

    # Only the owner has the provider session needed for resume, including
    # after it has thrown away the original API token and in-memory state.
    chat = remote.call(controller, remote.START, dict(start, requestId="chat", access="none", prompt="hello"))
    replicated(owner, controller, chat, "completed")
    owner.call("stop")
    owner.start()
    query = dict(ownerId=owner.identity, threadId=chat["threadId"])
    resumed = controller.change(remote.FOLLOW, **query, prompt="resume-check")
    result = replicated(owner, controller, resumed, "completed")
    assert any(item["turnId"] == resumed["turnId"] and item.get("text") == "resumed"
               for item in result["entries"])

    # Project turns use bounded replay with no tool details.
    query = dict(ownerId=owner.identity, threadId=first["threadId"])
    replay = controller.change(remote.FOLLOW, **query, prompt="paired-history")
    history = replicated(owner, controller, replay, "completed")
    assert history["entries"][-1]["text"] == "replayed"

    # The fixture truncates the tracked marker on its owner and then waits.
    marker = dict(projectId=project_id, path=MARKER)
    assert owner.call("file.read", **marker)["text"] == BASELINE
    assert controller.call("file.read", **marker)["text"] == BASELINE
    running = controller.change(remote.FOLLOW, **query, prompt="paired-edit")
    approve(owner, controller, running, "fileChange")
    owner.until("file.read", lambda f: f["text"] == "", **marker)
    assert controller.change(remote.STOP, ownerId=owner.identity, **running)["ok"]
    cancelled = replicated(owner, controller, running, "cancelled")
    assert len(cancelled["turns"]) == 3
    assert owner.call("file.read", **marker)["text"] == ""
    # A saved review replicates without applying it to the controller's files.
    patch = remote.call(owner, "changes.diff", running)
    assert patch["ownerId"] == owner.identity and patch["turnId"] == running["turnId"]
    assert patch["available"] and patch["preexisting"] == [] and len(patch["files"]) == 1
    mirrored = controller.until("changes.diff", lambda p: p == patch, **running)
    change = mirrored["files"][0]
    assert change["path"] == MARKER and change["status"] == "modified" and not change["truncated"]
    assert "-" + BASELINE in change["patch"]
    assert controller.call("file.read", **marker)["text"] == BASELINE
    owner.change("device.revoke", deviceId=controller.identity)
    remote.rejected(controller, remote.START, start, "forbidden")
    remote.rejected(controller, remote.FOLLOW, dict(query, requestId="revoked", prompt="tools"), "forbidden")
    assert len(remote.snapshot(owner, running, "cancelled")["turns"]) == 3


def main():
    args = remote.helpers["arguments"](__doc__, allow_local=True)
    fixture = remote.helpers["WORKSPACE"] / "crates/agents/tests/fixtures/codex.mjs"
    for local_owner in ([True, False] if args.host else [True]):
        here, there = remote.helpers["commands"](
            args, __file__,
            [str(fixture) if local_owner else "-"],
            ["-" if local_owner else str(remote.helpers["peer_path"](args, fixture))],
        )
        with remote.Peer(here, args.local) as a, remote.Peer(there, args.peer) as b:
            owner, controller = (a, b) if local_owner else (b, a)
            scenario(owner, controller)
        host = "local" if local_owner else "peer"
        print(f"Scripted Codex passed on {host} owner with shared account, tool result, resume, saved patch, stop and revocation")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
