#!/usr/bin/env python3
"""Merges a newer Blood release into our changed copies of pkg/ui and pkg/abi.

    python3 scripts/merge-upstream.py CLONE FROM TO [--write]

CLONE is a git clone of github.com/anomalyco/blood that has both tags, such as v0.0.23 and v0.0.24. Without
--write it only reports. It ends with what the tables of our own files in docs/ENGINE.md have wrong.
docs/ENGINE.md has the whole procedure.
"""
import argparse
import pathlib
import subprocess
import tempfile

import engine_files
from engine_files import PACKAGES, ROOT

# pkg/ui/mac/build-metallib.sh makes these from the merged shaders.
BUILT = {"pkg/ui/mac/shaders.metallib", "pkg/ui/mac/shaders_metallib.inc"}


def git(clone, *arguments):
    return subprocess.run(["git", "-C", clone, *arguments], capture_output=True, check=True).stdout


def files_at(clone, tag):
    """Path to blob id, so unchanged files need no reading."""
    found = {}
    for line in git(clone, "ls-tree", "-r", tag, *PACKAGES).decode().splitlines():
        details, path = line.split("\t")
        found[path] = details.split()[2]
    return found


def merge(ours, base, theirs):
    """The three-way merge and its number of conflicts."""
    with tempfile.TemporaryDirectory() as folder:
        paths = [pathlib.Path(folder, name) for name in ("ours", "base", "theirs")]
        for path, content in zip(paths, (ours, base, theirs)):
            path.write_bytes(content)
        labels = ["-L", "ours", "-L", "base", "-L", "upstream"]
        run = subprocess.run(["git", "merge-file", "-p", "--diff3", *labels, *paths], capture_output=True)
        if run.returncode > 127:
            raise SystemExit(run.stderr.decode())
        return run.stdout, run.returncode


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("clone")
    parser.add_argument("old")
    parser.add_argument("new")
    parser.add_argument("--write", action="store_true", help="write the merged files, with conflict markers")
    options = parser.parse_args()
    old, new = files_at(options.clone, options.old), files_at(options.clone, options.new)
    listed = subprocess.run(["git", "ls-files", *PACKAGES], cwd=ROOT, capture_output=True, check=True, text=True)
    held = set(listed.stdout.splitlines())

    for path in sorted(held):
        if path not in old and path not in new:
            print(f"only ours    {path}")
    for path in sorted(held & old.keys()):
        if path not in new:
            print(f"gone upstream  {path}")
            continue
        if old[path] == new[path]:
            continue
        if path in BUILT:
            print(f"build again  {path}")
            continue
        ours = (ROOT / path).read_bytes()
        base = git(options.clone, "cat-file", "blob", old[path])
        theirs = git(options.clone, "cat-file", "blob", new[path])
        merged, conflicts = (theirs, 0) if ours == base else merge(ours, base, theirs)
        print(f"{f'{conflicts} conflicts' if conflicts else 'merged':<12} {path}")
        if options.write:
            (ROOT / path).write_bytes(merged)
    for path in sorted(new.keys() - old.keys()):
        print(f"{'both added' if path in held else 'new upstream':<12} {path}")
    if options.write:
        engine_files.remember(new)
    for wrong in engine_files.differences(set(new)):
        print(wrong)


if __name__ == "__main__":
    main()
