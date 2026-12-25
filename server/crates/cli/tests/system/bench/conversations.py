"""Compare authenticated conversation reads using the same disposable profile."""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import runpy
import secrets
import tempfile
import time
from urllib.parse import urlsplit

here = Path(__file__).parent
http = runpy.run_path(str(here / "http_bench.py"))
service = runpy.run_path(str(here.parent / "live.py"))["service"]


@dataclass(repr=False)
class Fixture:
    full: str
    scoped: str
    selected: str
    all_ids: set
    allowed: set
    archived: set
    pinned: list


def seed(binary, root, password, count):
    """Exercise the public API with fake accounts. Never attach to an existing profile."""
    with service(binary, root, password) as (call, _, _):
        accounts = [call("account.save", requestId=f"account-{i}", agent="fake",
                         name=f"Fixture {i}", auth="none")["accountId"] for i in range(4)]
        folders = [None]
        for index in range(7):
            folder = root / f"sample-{index}"
            folder.mkdir()
            folders.append(call("project.register", requestId=f"register-{index}",
                                path=str(folder), trusted=False)["projectId"])
        selected = None
        allowed = set()
        all_ids = set()
        archived = set()
        pinned = []
        pending = []
        for index in range(count):
            account = accounts[(index // len(folders)) % len(accounts)]
            project = folders[index % len(folders)]
            params = dict(accountId=account, prompt=f"Conversation {index}")
            if project:
                params["projectId"] = project
            thread = call("thread.start", requestId=f"send-{index}", **params)["threadId"]
            pending.append(thread)
            all_ids.add(thread)
            if project == folders[1] and account == accounts[0]:
                selected = thread
                allowed.add(thread)
            if index % 7 == 0 or index % 11 == 0:
                call("thread.update", requestId=f"flag-{index}", threadId=thread,
                     archived=index % 7 == 0, pinned=index % 11 == 0)
            if index % 7 == 0:
                archived.add(thread)
            elif index % 11 == 0:
                pinned.append(thread)
            # Keep at most eight fixture turns in flight. Exclude all writes
            # and startup from the measurements.
            if len(pending) == 8 or index + 1 == count:
                deadline = time.monotonic() + 15
                while pending:
                    if time.monotonic() > deadline:
                        raise TimeoutError("fixture stalled")
                    if call("thread.read", threadId=pending[-1])["thread"]["status"] == "running":
                        time.sleep(.01)
                    else:
                        pending.pop()
        rows = call("thread.list", includeArchived=True)["threads"]
        if len(rows) != count or any(row["status"] != "completed" for row in rows):
            raise RuntimeError("incomplete fixture")
        full = call("client.issue", requestId="all", scopes=["read"])["token"]
        scoped = call("client.issue", requestId="scoped", scopes=["read"],
                      accountId=accounts[0], projectId=folders[1])["token"]
        return Fixture(full, scoped, selected, all_ids, allowed, archived, pinned)


def measure(binary, root, password, data, samples, out):
    with service(binary, root, password) as (_, _, url):
        all_reader = http["Client"](urlsplit(url), data.full)
        restricted = http["Client"](urlsplit(url), data.scoped)
        cases = [
            ("all", all_reader, "thread.list", {"includeArchived": True}, data.all_ids),
            ("active", all_reader, "thread.list", {}, data.all_ids - data.archived),
            ("restricted", restricted, "thread.list", {"includeArchived": True}, data.allowed),
            ("selected", restricted, "thread.read", {"threadId": data.selected}, {data.selected}),
        ]
        for n in range(samples + 3):
            for name, reader, method, params, expected in cases:
                start = time.perf_counter_ns()
                body = reader.call(method, **params)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                rows = body["threads"] if method == "thread.list" else [body["thread"]]
                if len(rows) != len(expected) or {t["threadId"] for t in rows} != expected:
                    raise RuntimeError("incorrect conversation visibility")
                if n >= 3:
                    out.setdefault(name, []).append(elapsed)


def measure_layout(binary, root, password, data, args):
    """Only the new binary sees section data. Check order and every membership."""
    sections = []
    with service(binary, root, password) as (call, _, _):
        call("sidebar.group", requestId="group", groupBy="host")
        for i in range(args.sections):
            name = f"Section {i}"
            new = call("section.create", requestId=f"section-{i}", name=name)
            sections.append(dict(sectionId=new["sectionId"], name=name, threadIds=[]))
        eligible = data.all_ids - data.archived - set(data.pinned)
        for i, thread in enumerate(sorted(eligible)):
            section = sections[i % args.sections]
            call("thread.update", requestId=f"move-{i}", threadId=thread,
                 placement=dict(kind="section", sectionId=section["sectionId"]))
            section["threadIds"].append(thread)

    expected = dict(groupBy="host", pinnedThreadIds=data.pinned, sections=sections)
    timings = dict(summaries=[], layout=[], combined=[])
    for _ in range(args.trials):
        with service(binary, root, password) as (_, _, url):
            reader = http["Client"](urlsplit(url), data.full)
            for n in range(args.samples + 3):
                start = time.perf_counter_ns()
                rows = reader.call("thread.list", includeArchived=True)["threads"]
                middle = time.perf_counter_ns()
                layout = reader.call("sidebar.read")
                end = time.perf_counter_ns()
                if (len(rows) != len(data.all_ids) or {r["threadId"] for r in rows} != data.all_ids
                        or layout != expected):
                    raise RuntimeError("incorrect layout or visible conversations")
                if n >= 3:
                    timings["summaries"].append((middle - start) / 1e6)
                    timings["layout"].append((end - middle) / 1e6)
                    timings["combined"].append((end - start) / 1e6)
    return timings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path)
    parser.add_argument("--threads", type=int, default=512)
    parser.add_argument("--trials", type=int, default=4)
    parser.add_argument("--samples", type=int, default=20)
    parser.add_argument("--sections", type=int, default=0,
                        help="also benchmark a dense layout on the after binary")
    args = parser.parse_args()
    if args.threads < 32 or args.trials < 1 or args.samples < 1:
        parser.error("choose at least 32 threads, one trial and one sample")
    if args.sections < 0 or (args.sections and not args.after):
        parser.error("choose a nonnegative section count and supply --after for layouts")
    versions = [("before", args.before.resolve(strict=True))]
    if args.after:
        versions.append(("after", args.after.resolve(strict=True)))
    results = {label: {} for label, _ in versions}
    with tempfile.TemporaryDirectory(prefix="miso-list-") as directory:
        root = Path(directory).resolve()
        password = secrets.token_urlsafe(32).encode()
        data = seed(versions[0][1], root, password, args.threads)
        for _ in range(args.trials):
            for label, binary in versions:
                measure(binary, root, password, data, args.samples, results[label])
            versions.reverse()
        if args.sections:
            results["after_with_sections"] = measure_layout(
                args.after.resolve(strict=True), root, password, data, args)
    print(json.dumps({"threads": args.threads, "sections": args.sections, "milliseconds": {
        label: {case: http["distribution"](values) for case, values in cases.items()}
        for label, cases in results.items()
    }}, indent=2))


if __name__ == "__main__":
    main()
