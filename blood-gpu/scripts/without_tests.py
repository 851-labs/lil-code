#!/usr/bin/env python3
"""Keeps build/without-tests: the workspace as an app's build loads it, without its `_tests.blood` files.

`blood check` loads those files too. So it passes when an app's own code uses a name that only a test has, and then
no app builds. `./b check` checks this folder as well. Its files are links to the real ones, and only what differs
is changed, because the compiler keeps what it knows of a file that stays: that takes 0.2 s instead of 15."""
import fcntl
import os
import pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
COPY = ROOT / "build/without-tests"


def wanted():
    """Each file of the copy, with the real one."""
    for name in ("workspace.blood", "package.lock"):
        yield COPY / name, ROOT / name
    for top in ("apps", "pkg"):
        for folder, _, files in os.walk(ROOT / top):
            for name in files:
                real = pathlib.Path(folder, name)
                if not name.endswith("_tests.blood"):
                    yield COPY / real.relative_to(ROOT), real


def is_same(link, real):
    try:
        return os.path.samefile(link, real)
    except FileNotFoundError:
        return False


def update():
    files = dict(wanted())
    for folder, _, names in os.walk(COPY, topdown=False):
        for name in names:
            if pathlib.Path(folder, name) not in files:
                os.unlink(os.path.join(folder, name))
        if not os.listdir(folder):
            os.rmdir(folder)
    for link, real in files.items():
        if is_same(link, real):
            continue
        link.parent.mkdir(parents=True, exist_ok=True)
        link.unlink(missing_ok=True)
        os.link(real, link)


if __name__ == "__main__":
    COPY.mkdir(parents=True, exist_ok=True)
    # Two checks at once would take each other's links away.
    with open(COPY.parent / "without-tests.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        update()
    print(COPY)
