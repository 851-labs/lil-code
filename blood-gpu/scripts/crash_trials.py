"""Ends the jobs of the File Explorer between any two steps that change a disk, starts again, and looks for what is lost
or left behind. ./b crash-trials [--lists N] [--seed N] [--kinds APFS HFS+ ExFAT FAT32] [--every N]

Everything happens in a new folder in the temporary directory: a home, and in it a disk image of each kind. A list of
random jobs runs once to its end, which tells how many steps it has. Then it runs again for each step, and ends there.
"""
import argparse
import concurrent.futures
import ctypes
import os
import pathlib
import random
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
# What the system keeps on a disk.
ITS_OWN = {".fseventsd", ".Spotlight-V100", ".Trashes", ".TemporaryItems", ".DS_Store"}
MARK = b"org.miso.trial"
FOLDERS = ["a", "a/deep", "b", "b/deep", "c"]
FILES = ["a/x.txt", "a/deep/x.txt", "a/deep/y.txt", "b/x.txt", "b/deep/x.txt", "c/z.txt", "x.txt"]
BIG = "a/deep/y.txt"
libc = ctypes.CDLL(None, use_errno=True)


def mark(path, value):
    if libc.setxattr(os.fsencode(path), MARK, value, len(value), 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "setxattr", str(path))


def mark_of(path):
    room = ctypes.create_string_buffer(256)
    size = libc.getxattr(os.fsencode(path), MARK, room, len(room), 0, 0)
    return room.raw[:size] if size >= 0 else None


def forgive(_, path, why):
    """On a disk without attributes the companion of a file goes with it."""
    if not issubclass(why[0], FileNotFoundError):
        raise why[1]


def text_of(name):
    text = f"text of {name}\n".encode()
    return text * 20_000 if name.endswith(BIG) else text


class Place:
    def __init__(self, top, kind):
        self.kind = kind
        self.home, self.data = top / "home", top / "data"
        self.disk, self.list, self.steps = self.home / "far", top / "list", top / "steps"
        self.disk.mkdir(parents=True)
        self.image = top / "disk.sparseimage"
        subprocess.run(["hdiutil", "create", "-quiet", "-type", "SPARSE", "-size", "60m", "-fs", kind, "-volname", "FAR", self.image], check=True)
        subprocess.run(["hdiutil", "attach", "-quiet", "-nobrowse", "-noautoopen", "-mountpoint", self.disk, self.image], check=True)

    def close(self):
        subprocess.run(["hdiutil", "detach", "-quiet", "-force", self.disk], check=False)

    def fill(self):
        for folder in (self.home, self.disk, self.data):
            folder.mkdir(exist_ok=True)
            for e in os.scandir(folder):
                if e.name in ITS_OWN or e.path == str(self.disk):
                    continue
                if e.is_dir(follow_symlinks=False):
                    shutil.rmtree(e.path, onerror=forgive)
                elif os.path.lexists(e.path):
                    os.unlink(e.path)
        for top in (self.home, self.disk):
            for name in FOLDERS:
                (top / name).mkdir()
                mark(top / name, b"folder")
            for name in FILES:
                path = top / name
                text = text_of(f"{top.name}/{name}")
                path.write_bytes(text)
                mark(path, text[:100])
                os.utime(path, (1_600_000_000, 1_600_000_000))

    def run(self, program, steps, stop=0):
        words = {"DYLD_INSERT_LIBRARIES": str(steps), "STEPS_TO": str(self.steps), "STOP_AT": str(stop)}
        self.steps.unlink(missing_ok=True)
        # The first path that it gets has to be real, as in the app.
        call = [program, self.home, self.data, self.disk, self.list]
        done = subprocess.run(call, env={"PATH": "/usr/bin:/bin"} | words, capture_output=True, timeout=120)
        count = int(self.steps.read_text()) if self.steps.exists() else 0
        return done.returncode, count, done.stdout.decode() + done.stderr.decode()

    def faults(self):
        """What is lost, not whole, or left behind."""
        found, out = set(), []
        known = {text_of(f"{top.name}/{name}") for top in (self.home, self.disk) for name in FILES}
        for top in (self.home, self.data / "trash"):
            for folder, folders, files in os.walk(top):
                folders[:] = [name for name in folders if name not in ITS_OWN]
                for name in folders + files:
                    path = pathlib.Path(folder) / name
                    short = path.relative_to(top.parent)
                    if name.startswith(".miso-"):
                        out.append(f"hidden {short}")
                    elif name.startswith("._"):
                        if name[2:] not in folders + files:
                            out.append(f"attributes without a file {short}")
                    elif name in folders:
                        if path != self.disk and mark_of(path) != b"folder" and " new" not in f" {name}":
                            out.append(f"bare folder {short}")
                    elif name not in ITS_OWN:
                        out += self.fault_of(path, short, known, found)
        out += [f"lost {text[:40]!r}" for text in known - found]
        out += [f"note {e.name}" for e in self.data.iterdir() if e.name.startswith(("Copies-", "Moves-", "Alias-"))]
        out += [f"shell {e.name}" for e in self.data.glob("cleared/*")]
        return out

    def fault_of(self, path, short, known, found):
        text = path.read_bytes()
        if text in known:
            whole = mark_of(path) == text[:100] and abs(path.stat().st_mtime - 1_600_000_000) <= 2
            if whole:
                found.add(text)
            return [] if whole else [f"without its attributes {short}"]
        if text[:4] == b"book":
            return []
        if path.suffix == ".zip" and zipfile.is_zipfile(path):
            with zipfile.ZipFile(path) as archive:
                return [] if archive.testzip() is None else [f"broken archive {short}"]
        return [f"not whole {short}, {len(text)} bytes"]


def any_list(rng, place):
    """One to three works on the files as they are at the start, and sometimes one is taken back."""
    lines = []
    for at in range(rng.randint(1, 3)):
        tops = [place.home, place.disk]
        items = []
        for _ in range(rng.randint(1, 3)):
            item = rng.choice(tops) / rng.choice(FILES + FOLDERS)
            if not any(item.is_relative_to(i) or i.is_relative_to(item) for i in items):
                items.append(item)
        into = rng.choice(tops) / rng.choice(FOLDERS + [""])
        work = rng.choice(["copy", "copy", "move", "move", "move", "trash", "duplicate", "alias", "compress", "folder",
                           "rename", "tag"])
        rest = [str(i) for i in items]
        if work in ("copy", "move", "alias", "folder"):
            rest.insert(0, str(into))
        if work == "rename":
            # Two of them change places.
            top = rng.choice(tops)
            rest = [str(top / "a"), "b", str(top / "b"), "a"] if rng.random() < 0.5 else [rest[0], "other.txt"]
        lines.append("\t".join([rng.choice(["replace", "both", "merge", "skip"]), work] + rest))
        if rng.random() < 0.4:
            lines.append(f"both\tundo\t{len(lines)}")
    return "\n".join(lines) + "\n"


def try_kind(kind, program, steps, lists, seed, every):
    """How many starts there were, and what was wrong."""
    top = pathlib.Path(os.path.realpath(tempfile.mkdtemp(prefix=f"miso-files-{os.getpid()}-")))
    rng, runs, wrong = random.Random(f"{seed} {kind}"), 0, []
    place = None
    try:
        place = Place(top, kind)
        for turn in range(lists):
            words = any_list(rng, place)
            shown = words.replace(str(place.home), "~").strip().replace("\n", " | ")
            place.fill()
            place.list.write_text(words)
            code, count, said = place.run(program, steps)
            runs += 1
            for fault in place.faults() + ([] if code == 0 and count else [f"ended with {code}: {said}"]):
                wrong.append(f"{kind} {turn} without a stop: {fault}  [{shown}]")
            for stop in range(1 + rng.randrange(every), count + 1, every):
                place.fill()
                place.list.write_text(words)
                code, _, _ = place.run(program, steps, stop)
                runs += 1
                # The next start can end too early in turn.
                place.list.write_text("")
                again = rng.randint(1, 60) if rng.random() < 0.3 else 0
                if again:
                    place.run(program, steps, again)
                code, _, said = place.run(program, steps)
                runs += 1
                for fault in place.faults() + ([] if code == 0 else [f"ended with {code}: {said}"]):
                    wrong.append(f"{kind} {turn} at {stop} of {count}, then {again}: {fault}  [{shown}]")
            print(f"{kind} {turn}: {count} steps, {len(wrong)} faults so far", file=sys.stderr, flush=True)
    finally:
        if place:
            place.close()
        # Never through a disk that is still there.
        if not os.path.ismount(top / "home" / "far"):
            shutil.rmtree(top, ignore_errors=True)
    return runs, wrong


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("program", type=pathlib.Path)
    parser.add_argument("--lists", type=int, default=10)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--every", type=int, default=1)
    parser.add_argument("--kinds", nargs="+", default=["APFS", "HFS+", "ExFAT", "FAT32"])
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="miso-steps-") as folder:
        steps = pathlib.Path(folder) / "steps.dylib"
        source = ROOT / "scripts" / "crash_steps.c"
        subprocess.run(["xcrun", "clang", "-std=c23", "-O1", "-dynamiclib", source, "-o", steps], check=True)
        with concurrent.futures.ProcessPoolExecutor(len(args.kinds)) as pool:
            tries = [pool.submit(try_kind, kind, args.program.resolve(), steps, args.lists, args.seed, args.every)
                     for kind in args.kinds]
            ends = [one.result() for one in tries]
    wrong = [line for _, lines in ends for line in lines]
    print("\n".join(wrong))
    print(f"{sum(runs for runs, _ in ends)} starts, {len(wrong)} faults")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
