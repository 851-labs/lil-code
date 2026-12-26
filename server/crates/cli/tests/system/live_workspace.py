"""Six opt-in subscription turns with two providers in one disposable workspace."""

import argparse
from pathlib import Path
import runpy
import secrets
import tempfile
import time
from urllib.parse import urlsplit

here = Path(__file__).parent
projects = runpy.run_path(str(here / "live_projects.py"))
managed = projects["managed"]
events = runpy.run_path(str(here / "live.py"))["events"]
request = projects["request"]
require = projects["require"]
Failure = projects["Failure"]
agents = ("codex", "claude")


def issue(owner, **filters):
    return owner("client.issue", requestId=secrets.token_hex(16), scopes=["read"], **filters)


def reader(endpoint, grant, **filters):
    def call(method, **params):
        return request(endpoint, grant["token"], method, params)

    current = call("client.current")
    require(current == dict(clientId=grant["clientId"], scopes=["read"],
                            accountId=filters.get("accountId"), projectId=filters.get("projectId")),
            "unexpected reader authority")
    return call


def rejected(call, code, method, **params):
    try:
        call(method, **params)
    except RuntimeError as error:
        require(str(error) == method + " returned " + code, "unexpected rejection of " + method)
        return
    raise Failure("expected rejection of " + method)


def connect(owner, agent):
    account = owner("account.save", requestId="save-" + agent, agent=agent,
                    name="Workspace QA", auth="subscription")
    aid = account["accountId"]
    bound = owner("account.bind", requestId="bind-" + agent, accountId=aid, connected=True)
    require(bound["auth"] == "subscription" and bound["credentialStatus"] == "localLogin",
            agent + " binding failed")
    result = owner("agent.inspect", agent=agent, accountId=aid)
    require(result["ready"] and result["status"] == "ready", agent + " sign-in unavailable")
    return aid


def submit(owner, read, event, agent, account, expected, *, project=None, previous=None):
    access = "read" if project else "none"
    data = dict(requestId=secrets.token_hex(16), access=access)
    if previous:
        method = "turn.start"
        data.update(threadId=previous["threadId"], expectedHeadTurnId=previous["turnId"],
                    prompt="Repeat your previous reply exactly. No tools or extra text.")
    else:
        method = "thread.start"
        data.update(accountId=account, agent=agent)
        if project:
            data.update(projectId=project,
                        prompt="Use read_file once on demo.txt. Reply with just the file contents.")
        else:
            data.update(prompt="Reply with exactly " + expected + ". No tools or extra text.")
    receipt = owner(method, **data)
    require(owner(method, **data) == receipt, "duplicate submission")
    if previous:
        require(receipt["threadId"] == previous["threadId"], "follow-up changed thread")
    deadline = time.monotonic() + 150
    while time.monotonic() < deadline:
        require(event() == b"changed", "unexpected stream event")
        snapshot = read("thread.read", threadId=receipt["threadId"], limit=1)
        thread, turn = snapshot["thread"], snapshot["turns"][-1]
        require(thread["accountId"] == account and thread["agent"] == agent
                and thread["projectId"] == project and thread["threadId"] == receipt["threadId"]
                and turn["turnId"] == receipt["turnId"], "provider or thread changed")
        require(thread["access"] == turn["access"] == access and not snapshot["pending"],
                "unexpected permission or approval")
        if turn["status"] == "running":
            continue
        projects["check_completed"](turn)
        items = snapshot["entries"]
        tools = [i["output"] for i in items if i["kind"] == "tool"]
        require(tools == (["Read demo.txt"] if project else []), "unexpected tool use")
        answer = "".join(i["text"] for i in items if i.get("role") == "assistant")
        require(answer.strip() == expected, "provider reply mismatch")
        print(agent, "follow-up" if previous else "project read" if project else "chat", "passed", flush=True)
        return receipt
    raise Failure("turn deadline")


def verify_lists(endpoint, read, scoped, receipts):
    visible = {t["threadId"] for t in read("thread.list")["threads"]}
    require(visible == {r["threadId"] for r in receipts.values()}, "incomplete workspace")
    for pair, grant in scoped.items():
        account, project = pair
        narrow = reader(endpoint, grant, accountId=account, projectId=project)
        own = receipts[pair]["threadId"]
        require([t["threadId"] for t in narrow("thread.list")["threads"]] == [own],
                "wrong account or project visible")
        require(narrow("thread.read", threadId=own) == read("thread.read", threadId=own),
                "inconsistent snapshot")
        for other in visible - {own}:
            rejected(narrow, "forbidden", "thread.read", threadId=other)


def run(session, folder, marker):
    replies = {agent: "OK_" + secrets.token_hex(6) for agent in agents}
    with managed["instance"](*session) as (owner, url):
        endpoint = urlsplit(url)
        grant = issue(owner)
        read = reader(endpoint, grant)
        for method, field in [("account.list", "accounts"), ("project.list", "projects"),
                              ("thread.list", "threads")]:
            require(read(method)[field] == [], "nonempty test profile")
        available = {a["agent"] for a in read("agent.list")["agents"] if a["available"]}
        require(set(agents) <= available, "missing provider configuration")
        rejected(read, "forbidden", "agent.inspect", agent="codex")
        project = owner("project.register", requestId="register", path=str(folder), trusted=True)["projectId"]
        require(read("project.list")["projects"][0]["projectId"] == project
                and not read("account.list")["accounts"], "project requires setup")
        accounts = {a: connect(owner, a) for a in agents}
        require(len(set(accounts.values())) == 2, "account reused across agents")
        require({a["agent"]: a["accountId"] for a in read("account.list")["accounts"]} == accounts,
                "account list mismatch")
        scoped = {}
        for aid in accounts.values():
            scoped[aid, None] = issue(owner, accountId=aid)
            scoped[aid, project] = issue(owner, accountId=aid, projectId=project)
        print("Empty workspace, project registration and both native sign-ins passed", flush=True)
        receipts = {}
        with events(endpoint, grant["token"]) as changed:
            for group in (None, project):
                for agent, aid in accounts.items():
                    expected = marker if group else replies[agent]
                    receipts[aid, group] = submit(owner, read, changed, agent, aid, expected, project=group)
        verify_lists(endpoint, read, scoped, receipts)
        require(not projects["git"](folder, "status", "--porcelain"), "project changed")

    with managed["instance"](*session) as (owner, url):
        endpoint = urlsplit(url)
        read = reader(endpoint, grant)
        verify_lists(endpoint, read, scoped, receipts)
        with events(endpoint, grant["token"]) as changed:
            for agent, aid in accounts.items():
                # Point new drafts at the other harness. The second follow-up
                # even runs with the first account disconnected.
                other = next(name for name in agents if name != agent)
                for key, value in [("defaultAgent", other), ("defaultAccountId", accounts[other])]:
                    owner("preferences.set", requestId=key + agent, key=key, value=value)
                prior = receipts[aid, None]
                current = submit(owner, read, changed, agent, aid, replies[agent], previous=prior)
                owner("account.bind", requestId="unbind-" + agent, accountId=aid, connected=False)
                rejected(owner, "reauth_required", "turn.start", requestId="blocked-" + agent,
                         threadId=current["threadId"], expectedHeadTurnId=current["turnId"],
                         prompt="No provider should receive this message.", access="none")
                snapshot = read("thread.read", threadId=current["threadId"])
                require(len(snapshot["turns"]) == 2 and snapshot["thread"]["accountId"] == aid,
                        "disconnected thread changed")
        verify_lists(endpoint, read, scoped, receipts)
        for client in [grant, *scoped.values()]:
            owner("client.revoke", requestId=secrets.token_hex(16), clientId=client["clientId"])
        rejected(read, "unauthorized", "thread.list")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("binary", *agents):
        parser.add_argument("--" + name, type=Path, required=True)
    parser.add_argument("--allow-inference", action="store_true", required=True)
    args = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory(prefix="miso-workspace-") as directory:
            root = Path(directory).resolve()
            folder = root / "project"
            marker = "READ_" + secrets.token_hex(6)
            projects["repository"](folder, marker + "\n")
            flags = ["--provider-network", "--codex", args.codex.resolve(strict=True),
                     "--claude", args.claude.resolve(strict=True)]
            run((args.binary.resolve(strict=True), root, secrets.token_urlsafe(32).encode(), flags),
                folder, marker)
        print("Mixed history, restart, scoped readers, disconnect and revocation passed", flush=True)
        return 0
    except Exception as error:
        projects["report"]("workspace", error)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
