"""Removes the disks and folders that a stopped test of Miso Files left: a test that is ended from outside can't do it.
Only those whose processes have ended, by the number in the folder's name. The next run calls this first."""

import datetime
import os
import pathlib
import re
import shutil
import subprocess
import sys

# The temporary folders of the tests' runner, each with those of its tests in it, and those of ./b crash-trials.
RUNNER, TEST = re.compile(r"\.bt\.blood-tmp-(\d+)-\d+"), re.compile(r"\.miso-files\.blood-tmp-(\d+)-\d+")
TRIAL = re.compile(r"miso-files-(\d+)-\w+")


def runs(process, folder):
    """Whether the process that made the folder still runs. A younger one with its number is another."""
    said = subprocess.run(["ps", "-o", "lstart=", "-p", str(process)], capture_output=True, text=True,
                          env={**os.environ, "LC_ALL": "C"}, check=False).stdout.strip()
    if not said:
        return False
    began = datetime.datetime.strptime(said, "%a %b %d %H:%M:%S %Y").timestamp()
    return began <= folder.lstat().st_birthtime + 2


def left(top):
    """The folders in the temporary folder that nobody needs any more."""
    for folder in top.iterdir():
        if folder.is_symlink() or not folder.is_dir() or folder.lstat().st_uid != os.getuid():
            continue
        runner, trial = RUNNER.fullmatch(folder.name), TRIAL.fullmatch(folder.name)
        makers = []
        if trial:
            makers = [trial[1]]
        elif runner:
            tests = [m for e in folder.iterdir() if (m := TEST.fullmatch(e.name))]
            # Not one of Miso Files otherwise.
            makers = [runner[1]] + [m[1] for m in tests] if tests else []
        if makers and not any(runs(process, folder) for process in makers):
            yield folder


def disks_in(folder):
    said = subprocess.run(["mount"], capture_output=True, text=True, check=True).stdout
    places = [line.split(" on ", 1)[1].rsplit(" (", 1)[0] for line in said.splitlines() if " on " in line]
    return [place for place in places if place.startswith(f"{folder}/")]


def temporary():
    said = subprocess.run(["getconf", "DARWIN_USER_TEMP_DIR"], capture_output=True, text=True, check=True).stdout
    return pathlib.Path(os.path.realpath(said.strip()))


def main():
    for folder in list(left(temporary())):
        for disk in disks_in(folder):
            subprocess.run(["hdiutil", "detach", "-quiet", "-force", disk], check=False)
        # Never through a disk that is still there.
        if disks_in(folder):
            print(f"leftover disks: {folder.name} is still in use", file=sys.stderr)
            continue
        subprocess.run(["chflags", "-R", "-P", "nouchg", folder], check=False, capture_output=True)
        shutil.rmtree(folder, ignore_errors=True)


if __name__ == "__main__":
    main()
