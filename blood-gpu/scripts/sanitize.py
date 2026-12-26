#!/usr/bin/env python3
"""Runs the tests that reach C of ours under Apple's sanitizers: ./b sanitize [asan|ubsan|tsan ...] [FOLDER ...].
asan finds bad and freed memory, ubsan undefined arithmetic in the C, and tsan data races. Without a folder it takes
each one with C in it, but for the engine, which follows upstream, and tables of shapes. It adds the threads of the
connection to the server.

Each folder runs on its own under each sanitizer, so a run needs little memory and says what is wrong where. Tests on
virtual time can't run natively. They are counted, and don't fail the run."""
import os
import re
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOOLS = ("asan", "ubsan", "tsan")
TABLES = ("shapes.c", "own.c", "marks.c", "sources.c")
# A block that goes to dispatch_apply or to Metal is copied on the way, where tsan sees no order between that copy and
# the thread that runs it. Only the copy itself is left out, and not what the block does.
QUIET = "race:__copy_helper_block_\n"
# The engine's tests build small Mac programs with `xcrun clang`. This stands in for xcrun and has them checked too.
XCRUN = """#!/bin/sh
case "$*" in
*-fsyntax-only*) ;;
*clang*pkg/ui/mac*) exec /usr/bin/xcrun "$@" -g -fno-sanitize-recover=all -fsanitize="$MISO_SANITIZER" ;;
esac
exec /usr/bin/xcrun "$@"
"""
CLANG = {"asan": "address", "ubsan": "undefined", "tsan": "thread"}


def folders():
    found = {"apps/chat/connection"}
    for top in ("apps", "pkg"):
        for file in [*(ROOT / top).rglob("*.m"), *(ROOT / top).rglob("*.c")]:
            where = file.parent.relative_to(ROOT).as_posix()
            if not where.startswith(("pkg/ui", "pkg/abi")) and file.name not in TABLES:
                found.add(where)
    return sorted(found)


def main():
    blood, words = sys.argv[1], sys.argv[2:]
    tools = [w for w in words if w in TOOLS] or TOOLS
    chosen = [w.rstrip("/") for w in words if w not in TOOLS] or folders()
    for where in chosen:
        if not (ROOT / where).is_dir():
            sys.exit(f"sanitize: {where} is no folder. Give its path, such as pkg/disk")
    quiet = ROOT / "build/tsan-quiet.txt"
    quiet.parent.mkdir(exist_ok=True)
    quiet.write_text(QUIET)
    xcrun = ROOT / "build/sanitized/xcrun"
    xcrun.parent.mkdir(exist_ok=True)
    xcrun.write_text(XCRUN)
    xcrun.chmod(0o755)
    env = {**os.environ, "MISO_BACKGROUND": "1", "TSAN_OPTIONS": f"suppressions={quiet}",
           "PATH": f"{xcrun.parent}:{os.environ['PATH']}"}
    failed = False
    for tool in tools:
        for where in chosen:
            began = time.monotonic()
            # Everything takes many times as long, tsan most of all.
            run = subprocess.run(
                [blood, "test", where, f"--{tool}", "--timeout", "180", "--skip-tag", "real-server"],
                cwd=ROOT, capture_output=True, text=True, env={**env, "MISO_SANITIZER": CLANG[tool]})
            text = run.stdout + run.stderr
            found = re.findall(r"\b(picked|passed|failed|refused)=(\d+)", text.split("listed=")[-1])
            count = {word: int(n) for word, n in found}
            virtual = len(re.findall(r"^refused .*(?:virtual|native).*", text, re.M))
            ok = run.returncode == 0 or count and not count["failed"] and count["refused"] == virtual and count["passed"]
            passed, bad, refused = (count.get(word, 0) for word in ("passed", "failed", "refused"))
            took = time.monotonic() - began
            print(f"{'ok    ' if ok else 'FAILED'} {tool:5} {where}: {passed} passed, {bad} failed, "
                  f"{refused} can't run, {took:.0f} s", flush=True)
            if not ok:
                failed = True
                log = ROOT / f"build/{tool}-{where.replace('/', '-')}.log"
                log.write_text(text)
                print(f"       all of it: {log.relative_to(ROOT)}", flush=True)
    sys.exit(failed)


if __name__ == "__main__":
    main()
