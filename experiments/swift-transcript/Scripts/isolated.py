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
