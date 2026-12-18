#!/usr/bin/env python3
"""Delay while the Playground window benchmark is active. Never publish interrupted output."""
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time


def fresh(marker):
    if marker:
        try:
            return time.time() - marker.stat().st_mtime < 300
        except FileNotFoundError:
            pass
    return False


def suspend_compilation(child, marker):
    # SwiftPM can start compiler workers in separate process groups. Stop the
    # parent first, then descend only through children of this invocation.
    paused = []

    def pause(pid):
        try:
            os.kill(pid, signal.SIGSTOP)
        except ProcessLookupError:
            return
        paused.append(pid)
        children = subprocess.run(["pgrep", "-P", str(pid)], capture_output=True, text=True)
        for value in children.stdout.split():
            pause(int(value))

    try:
        print("Pausing untimed SwiftPM work.", file=sys.stderr)
        pause(child.pid)
        while fresh(marker):
            time.sleep(1)
    finally:
        for pid in reversed(paused):
            try:
                os.kill(pid, signal.SIGCONT)
            except ProcessLookupError:
                pass


def run(command):
    path = os.getenv("TRANSCRIPT_WINDOW_MARKER")
    marker = Path(path) if path else None
    while fresh(marker):
        print("Deferring while window measurements are active.", file=sys.stderr)
        time.sleep(10)
    with tempfile.TemporaryFile() as output:
        child = subprocess.Popen(command, stdout=output, start_new_session=True)
        try:
            while True:
                if fresh(marker):
                    if command[:2] in (["swift", "build"], ["swift", "test"]):
                        suspend_compilation(child, marker)
                        continue
                    print("Window measurements overlapped. Discarding this run.", file=sys.stderr)
                    return 75
                if child.poll() is not None:
                    break
                time.sleep(0.05)
            if child.returncode:
                return child.returncode
            output.seek(0)
            while data := output.read(1 << 20):
                sys.stdout.buffer.write(data)
            return 0
        finally:
            if child.poll() is None:
                os.killpg(child.pid, signal.SIGTERM)
                child.wait()


if __name__ == "__main__":
    sys.exit(run(sys.argv[1:]))
