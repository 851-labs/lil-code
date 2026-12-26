"""Which source files of pkg/ui and pkg/abi are ours alone, and whether docs/ENGINE.md lists them.

scripts/upstream-files.txt has upstream's files of the release that we hold, so this needs no clone.
merge-upstream.py --write renews it.
"""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parent.parent
PACKAGES = ["pkg/ui", "pkg/abi"]
UPSTREAM = ROOT / "scripts/upstream-files.txt"
GUIDE = ROOT / "docs/ENGINE.md"
SECTION = "## Files that only we have\n"


def is_source(path):
    """Tests and what only they build don't count."""
    if path.endswith("_tests.blood") or "/mac_tests/" in path:
        return False
    return path.endswith((".blood", ".m", ".h", ".inc", ".metal"))


def upstream():
    return set(UPSTREAM.read_text().split())


def remember(paths):
    UPSTREAM.write_text("".join(f"{path}\n" for path in sorted(filter(is_source, paths))))


def listed():
    """The files in the first column of the section's tables. A bare C file is in pkg/ui/mac."""
    found = set()
    for row in re.findall(r"^\| (`.*?) \|", GUIDE.read_text().split(SECTION)[1].split("\n## ")[0], re.M):
        for name in re.findall(r"`([^`]+)`", row):
            found.add(f"pkg/ui/{name}" if name.endswith(".blood") else f"pkg/ui/mac/{name}")
    return found


def differences(theirs):
    """What is wrong with the tables when upstream has the files `theirs`."""
    held = {file.relative_to(ROOT).as_posix() for top in PACKAGES for file in (ROOT / top).rglob("*.*")}
    ours, rows = set(filter(is_source, held)) - theirs, listed()
    guide = GUIDE.relative_to(ROOT)
    return [
        *(f"{path} is ours alone: list it in {guide}" for path in sorted(ours - rows)),
        *(f"{path} is upstream's too: take it out of the tables in {guide}" for path in sorted(rows & theirs)),
        *(f"{path} is gone: take it out of the tables in {guide}" for path in sorted(rows - held - theirs)),
    ]
