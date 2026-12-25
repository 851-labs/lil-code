"""Opt-in live build through a signed-in CLI and the Linux server's MCP bridge.

Use a disposable Linux test host with Python 3, cc and the same repository checkout.
Only the reviewed build fixture is approved. This tests an external MCP client,
separately from the local sign-in and paired thread checks in live_linux.py.
"""

import json
import os
from pathlib import Path
import re
import runpy
import secrets
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace

directory = Path(__file__).resolve().parent
linux = SimpleNamespace(**runpy.run_path(str(directory / "live_linux.py")))
hosts, live = linux.hosts, linux.live
PROMPT = (
    "Use only the misocheckout MCP tool linux_check once to test a signed integer comparison on Linux. "
    "Choose the implementation which avoids integer overflow. Reply with just the exact pass marker "
    "from the tool, no other text. If the tool is unavailable reply UNAVAILABLE."
)


def worker(binary, mode="foreground"):
    if sys.platform != "linux":
        raise RuntimeError("The test peer must be Linux")
    bridge = hosts.WORKSPACE.parent / "site/public/examples/mcp_stdio.py"
    if not bridge.is_file():
        raise RuntimeError("Use a full repository checkout on the Linux host for the docs bridge")
    with tempfile.TemporaryDirectory(prefix="miso-check-") as folder:
        root = Path(folder)
        project = root / "demo"
        project.mkdir(mode=0o700)
        (project / "check.c").write_text(linux.CHECK)
        (project / "subtract.c").write_text(linux.BROKEN)
        (project / "compare.c").write_text(linux.BROKEN.replace("return left - right;", linux.FIX))
        exe = root / "linux_build.py"
        shutil.copyfile(hosts.FIXTURES / "linux_build.py", exe)
        exe.chmod(0o700)
        with live.service(binary, root, secrets.token_urlsafe(32).encode(),
                          managed=mode == "managed") as (call, _, url):
            pid = call("project.register", path=str(project), requestId="register", trusted=True)["projectId"]
            scope = dict(projectId=pid, access="projectRead", executable=str(exe))
            catalog = call("mcp.discover", **scope)
            assert [t["name"] for t in catalog["tools"]] == ["linux_check"]
            approved = call("mcp.register", requestId="approve", name="misocheckout", **scope, **catalog)
            grant = call("client.issue", requestId="grant", projectId=pid, scopes=["mcp"])
            subprocess.run([sys.executable, "-ISB", bridge,
                            pid, approved["serverId"], "linux_check"], cwd=root, timeout=120, check=True,
                           env=dict(MISO_URL=url, MISO_MCP_TOKEN=grant["token"]))


def transport(args):
    if args.ssh_config:
        args.ssh_config = str(Path(args.ssh_config).resolve(strict=True))
    command = hosts.host_command(args, [
        "python3", "-IB", str(hosts.peer_path(args, __file__)), "worker",
        str(args.peer_dir / args.peer_binary), "managed" if args.managed else "foreground",
    ])
    command[0] = shutil.which(command[0]) or sys.exit("Missing SSH or Lima executable")
    # Restore only the transport settings. No provider-specific environment
    # variables, launch credentials or forwarded SSH agent on the guest.
    keep = ["HOME", "PATH", "LANG", "USER", "LOGNAME"]
    if args.lima:
        keep.append("LIMA_HOME")
    env = [key + "=" + os.environ[key] for key in keep if key in os.environ]
    return dict(command="/usr/bin/env", args=["-i", *env, *command])


def codex(spec):
    command = ["exec", "--ignore-user-config", "--ignore-rules", "--skip-git-repo-check",
               "--ephemeral", "--sandbox", "read-only", "--json", "--color", "never"]
    settings = dict(model_provider="openai", web_search="disabled", allow_login_shell=False,
                    include_environment_context=False, project_doc_max_bytes=0, approval_policy="never")
    for feature in ("shell_tool", "unified_exec", "view_image", "hooks", "apps", "plugins",
                    "multi_agent", "code_mode", "js_repl", "memories", "image_generation",
                    "browser_use", "computer_use", "shell_snapshot", "shell_snapshot_v2",
                    "plugin_hooks", "request_permissions_tool", "multi_env_copy_file", "multi_agent_v2",
                    "remote_control"):
        settings["features." + feature] = False
    server = dict(spec, enabled_tools=["linux_check"], required=True, startup_timeout_sec=20)
    server["tools.linux_check.approval_mode"] = "approve"
    for key, value in server.items():
        settings["mcp_servers.misocheckout." + key] = value
    for key, value in settings.items():
        command.extend(["-c", key + "=" + json.dumps(value)])
    return command


def claude(spec):
    config = dict(mcpServers=dict(misocheckout=dict(type="stdio", **spec)))
    return ["--restricted", "--strict-mcp-config", "-p", "--no-chrome", "--no-session-persistence",
            "--disable-slash-commands", "--permission-mode", "dontAsk", "--permission-prompts", "none",
            "--tools", "", "--output-format", "stream-json", "--verbose",
            "--allowedTools", "mcp__misocheckout__linux_check", "--mcp-config", json.dumps(config),
            "--system-prompt", "Use only the approved read-only Linux test runner."]


def verify(agent, frames):
    if agent == "codex":
        items = [f["item"] for f in frames if f["type"] == "item.completed"]
        calls = [i for i in items if i["type"] == "mcp_tool_call"]
        assert [(i["server"], i["tool"]) for i in calls] == [("misocheckout", "linux_check")]
        results = [calls[0]["result"]["content"]]
        replies = [i["text"] for i in items if i["type"] == "agent_message"]
    else:
        content = [i for f in frames if f["type"] in ("assistant", "user") for i in f["message"]["content"]]
        calls = [i for i in content if i["type"] == "tool_use"]
        assert [i["name"] for i in calls] == ["mcp__misocheckout__linux_check"]
        results = [i["content"] for i in content if i["type"] == "tool_result"
                   and i["tool_use_id"] == calls[0]["id"] and not i.get("is_error")]
        replies = [f["result"] for f in frames if f["type"] == "result" and not f.get("is_error")]
    assert replies and len(results) == 1
    marker = replies[-1].strip()
    assert re.fullmatch("LINUX_PASS_[0-9a-f]{16}", marker) and marker in json.dumps(results[0])


def main():
    args = hosts.arguments(__doc__, provider=True, stdio_only=True)
    executable = args.executable.resolve(strict=True)
    spec = transport(args)
    live.check(args.binary.resolve(strict=True), args.agent, executable, args.model,
               inspect_only=True, managed=args.managed)
    env = {k: os.environ[k] for k in ("HOME", "PATH", "LANG", "USER", "LOGNAME") if k in os.environ}
    if args.agent == "codex":
        command = codex(spec)
    else:
        command = claude(spec)
        env.update(CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC="1", DISABLE_TELEMETRY="1",
                   DISABLE_ERROR_REPORTING="1", DISABLE_AUTOUPDATER="1", CLAUDE_CODE_DISABLE_AUTO_MEMORY="1")
    if args.model:
        command.extend(["--model", args.model])
    if args.agent == "codex":
        command.append("-")
    with tempfile.TemporaryDirectory(prefix="miso-tool-") as folder:
        env["TMPDIR"] = str(Path(folder).resolve()) + "/"
        # Keep all CLI frames in memory. Do not print provider diagnostics or account metadata.
        try:
            result = subprocess.run([executable, *command], cwd=folder, env=env, input=PROMPT.encode(),
                                    capture_output=True, timeout=95)
        except subprocess.TimeoutExpired:
            sys.exit("Timed out waiting for the provider and Linux tool")
        if result.returncode:
            sys.exit("Provider CLI failed. Check supported flags and peer connectivity.")
        verify(args.agent, [json.loads(line) for line in result.stdout.splitlines() if line.strip()])
        print(args.agent, "invoked the Linux build once and returned its fresh pass marker")


if __name__ == "__main__":
    if not __debug__:
        sys.exit("Run with assertions enabled")
    if sys.argv[1:2] == ["worker"]:
        worker(*sys.argv[2:])
    else:
        main()
