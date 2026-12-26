"""Matched text-only subscription smoke test on an already signed-in host.

Each pair uses two disposable server profiles and four short messages per
profile, through the native provider CLI. This consumes subscription usage.
Only timings, phase names and optional child counts are reported. Use trusted
local builds. The optional check samples direct children of the test server
100 ms after each turn. It never collects command lines or writes process IDs.
"""
import argparse
import json
import os
from pathlib import Path
import runpy
import secrets
import subprocess
import sys
import tempfile
import time

server = runpy.run_path(str(Path(__file__).parents[1] / "live.py"))["server"]


class Failure(Exception):
    """Only fixed diagnostics may leave the harness."""


def check(condition, message):
    if not condition:
        raise Failure(message)


def chat(call, event, account, previous, marker, phase):
    params = dict(requestId=secrets.token_hex(16), access="none")
    if previous:
        method = "turn.start"
        params.update(threadId=previous["threadId"], expectedHeadTurnId=previous["turnId"],
                      prompt="Repeat your previous reply exactly. No tools or other text.")
    else:
        method = "thread.start"
        params.update(accountId=account,
                      prompt=f"Respond with exactly {marker}. No tools or other text.")
    started = time.monotonic()
    receipt = call(method, **params)
    accepted = time.monotonic()
    first = None
    while time.monotonic() - started < 120:
        if event() != b"changed":
            continue
        snapshot = call("thread.read", threadId=receipt["threadId"], limit=1)
        now = time.monotonic()
        thread = snapshot["thread"]
        check(thread["accountId"] == account and thread["projectId"] is None
              and thread["access"] == "none" and thread["turnId"] == receipt["turnId"],
              "unexpected authority or receipt")
        check(not snapshot["pending"] and all(i["kind"] != "tool" for i in snapshot["entries"]),
              "unexpected tool activity")
        text = "".join(i["text"] for i in snapshot["entries"] if i.get("role") == "assistant")
        if text and first is None:
            first = now
        if thread["status"] == "running":
            continue
        if thread["status"] != "completed":
            code = snapshot["turns"][-1].get("error")
            if code not in ("usage_limit", "rate_limited", "reauth_required", "worker_failed",
                            "timeout", "sandbox_unavailable", "model_unavailable", "resume_unavailable"):
                code = "unknown"
            raise Failure(f"{phase} turn did not complete ({code})")
        check(first is not None and text.strip() == marker, "unexpected reply")
        check(call(method, **params) == receipt, "duplicate receipt changed")
        return receipt, dict(phase=phase, acceptedMs=round(1000*(accepted-started), 2),
                             firstTextMs=round(1000*(first-started), 2),
                             settledMs=round(1000*(now-started), 2))
    raise Failure("timeout")


def children(pid):
    # Restrict the query to this trial. The server is the harness's only
    # long-lived child. Include no provider names, arguments or environment.
    with subprocess.Popen(["/usr/bin/pgrep", "-P", str(pid)], stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        out, _ = proc.communicate(timeout=5)
        check(proc.returncode in (0, 1), "could not sample process count")
        return {int(value) for value in out.split()} - {proc.pid}


def trial(binary, agent, executable, observe):
    with tempfile.TemporaryDirectory(prefix="miso-subscription-") as tmp:
        root = Path(tmp).resolve()
        with server(binary, agent, executable, root, secrets.token_urlsafe(32).encode()) as (call, event):
            check(not call("project.list")["projects"] and not call("account.list")["accounts"],
                  "expected a fresh profile")
            account = call("account.save", requestId="save", agent=agent,
                           name="Subscription QA", auth="subscription")["accountId"]
            bound = call("account.bind", requestId="bind", accountId=account, connected=True)
            check(bound["auth"] == "subscription" and bound["credentialStatus"] == "localLogin",
                  "a local subscription is required")
            info = call("agent.inspect", agent=agent, accountId=account)
            check(info["ready"] and info["status"] == "ready", "subscription unavailable")
            if observe:
                pid, = children(os.getpid())
                check(not children(pid), "unexpected child before first prompt")
            samples = []
            seen = set()

            def record(sample):
                if observe:
                    time.sleep(0.1)
                    idle = children(pid)
                    sample.update(idleChildren=len(idle), previouslySeen=len(idle & seen))
                    seen.update(idle)
                samples.append(sample)

            chats = []
            for phase in ("first", "additional"):
                marker = "OK_" + secrets.token_hex(5)
                receipt, sample = chat(call, event, account, None, marker, phase)
                record(sample)
                chats.append((receipt, marker))
            for receipt, marker in chats:
                _, sample = chat(call, event, account, receipt, marker, "followUp")
                record(sample)
            call("account.bind", requestId="disconnect", accountId=account, connected=False)
        check(not any(f.name in ("auth.json", ".credentials.json") for f in (root/"profile").rglob("*")),
              "login reference retained")
        return samples


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--baseline", type=Path, required=True)
    p.add_argument("--candidate", type=Path, required=True)
    p.add_argument("--agent", choices=["codex", "claude"], required=True)
    p.add_argument("--executable", type=Path, required=True)
    p.add_argument("--pairs", type=int, choices=[2, 4, 6], default=2)
    p.add_argument("--observe-children", action="store_true",
                   help="Count idle server children with /usr/bin/pgrep after each turn")
    p.add_argument("--allow-inference", action="store_true", required=True)
    args = p.parse_args()
    try:
        executable = args.executable.resolve(strict=True)
        builds = [(name, getattr(args, name).resolve(strict=True)) for name in ("baseline", "candidate")]
        for pair in range(args.pairs):
            for name, binary in builds:
                samples = trial(binary, args.agent, executable, args.observe_children)
                print(json.dumps(dict(agent=args.agent, build=name, pair=pair+1, samples=samples)), flush=True)
            builds.reverse()
    except Failure as error:
        print(name, str(error), file=sys.stderr)
        return 1
    except Exception as error:
        print("Check failed", type(error).__name__, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
