#!/usr/bin/env python3
"""Runs our apps without a window and drives them from the command line. `./b drive help` says how.

The app does the work, in pkg/replay/drive.blood. This starts it, finds its socket and prints its answers.
"""
import argparse
import fcntl
import json
import os
import pathlib
import re
import shutil
import signal
import socket
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
FOLDER = pathlib.Path(os.environ.get("TMPDIR") or "/tmp") / "miso-drive"
APPS = {"code": "code", "pixelbook": "pixelbook", "miso-ui": "miso_ui", "file-explorer": "file_explorer", "git": "git"}
READY_S, ANSWER_S, STOP_S = 30, 60, 8

HELP = """Runs an app without a window, a Dock icon or a permission, and drives it from separate commands.

  ./b drive start code FOLDER [--name NAME] [flags]   or pixelbook STORY, miso-ui SECTION, file-explorer FOLDER, or git
  ./b drive box FOLDER                  a new throwaway home and data folder, for file-explorer --home --data
  ./b drive tree [--json] [--full]      what is there, with a number for every control
  ./b drive do 'press #12' 'type hello' 'key cmd+s'
  ./b drive shot OUT.png                a picture of the window at rest
  ./b drive wait | logs | list
  ./b drive stop [NAME ... | --all]

Every command but start and list takes --name NAME. Without it the only app of this checkout is meant.
docs/TOOLS.md has the rest.
"""


class Problem(Exception):
    pass


def alive(name):
    """The process that holds the name, or None. A lock goes with its process, whatever happens to that."""
    try:
        with open(FOLDER / f"{name}.lock") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_SH | fcntl.LOCK_NB)
            except OSError:
                return int(lock.read() or 0) or None
    except (OSError, ValueError):
        pass
    return None


def box(folder):
    """Makes a home and a data folder for a trial with real files. Only new ones get the marker that the app wants."""
    try:
        top = pathlib.Path(folder)
        top.mkdir()
        top = top.resolve()
        for name in ("home", "data"):
            (top / name).mkdir()
            (top / name / ".miso-throwaway").write_text(str(top / name))
    except OSError as e:
        raise Problem(f"can't make {folder}: {e.strerror}") from None
    print(f"--home {top / 'home'} --data {top / 'data'}")


def forget(name):
    for end in ("sock", "lock", "json"):
        (FOLDER / f"{name}.{end}").unlink(missing_ok=True)
    shutil.rmtree(FOLDER / f"{name}.data", ignore_errors=True)


def notes(name):
    """What `start` wrote about an app, or None when somebody else started it."""
    try:
        return json.loads((FOLDER / f"{name}.json").read_text())
    except (OSError, ValueError):
        return None


def running():
    """The names of the apps that drive started and that still run, with their notes."""
    found = {}
    for path in sorted(FOLDER.glob("*.json")):
        if alive(path.stem):
            found[path.stem] = notes(path.stem) or {}
        else:
            forget(path.stem)
    return found


def mine(apps):
    return [name for name, about in apps.items() if about.get("root") == str(ROOT)]


def chosen(name):
    if name:
        if not alive(name):
            raise Problem(f"no app called {name} is running")
        return name
    names = mine(running())
    if len(names) == 1:
        return names[0]
    raise Problem("say which one with --name: " + ", ".join(names) if names else "no app is running, see start")


class Line:
    """A connection to an app."""

    def __init__(self, name):
        self.name = name
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(ANSWER_S)
        self.socket.connect(str(FOLDER / f"{name}.sock"))
        self.file = self.socket.makefile("rb")

    def ask(self, request):
        if "\n" in request:
            raise Problem("one line at a time")
        try:
            self.socket.sendall(request.encode() + b"\n")
            answer = self.file.readline()
        except TimeoutError:
            raise Problem(f"{self.name} didn't answer in {ANSWER_S} s, see logs") from None
        except (BrokenPipeError, ConnectionResetError):
            answer = b""
        if not answer:
            raise Problem(f"{self.name} has ended, see logs")
        answer = json.loads(answer)
        if not answer["ok"]:
            raise Problem(answer["error"])
        return answer


def line_to(name):
    name = chosen(name)
    try:
        return Line(name)
    except OSError as e:
        raise Problem(f"can't reach {name}: {e.strerror}") from None


def start(args, rest):
    FOLDER.mkdir(mode=0o700, exist_ok=True)
    apps = running()
    name = args.name
    if name is None:
        number = 1
        while alive(f"{args.app}-{number}"):
            number += 1
        name = f"{args.app}-{number}"
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,31}", name):
        raise Problem(f"{name} is no name of letters, digits and dashes, 32 at most")
    if name in apps or alive(name):
        raise Problem(f"an app called {name} is running already")
    # The list of recent projects of the person stays as it is.
    if args.app == "code" and "--data" not in rest:
        rest = [*rest, "--data", str(FOLDER / f"{name}.data")]
    command = [str(ROOT / "build" / APPS[args.app]), *rest, "--headless", "--listen", name]
    log = FOLDER / f"{name}.log"
    # MISO_BACKGROUND keeps voices quiet, and everything else that a replay may not do.
    with open(log, "wb") as out:
        app = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=out, stderr=out, start_new_session=True,
                               env={**os.environ, "MISO_BACKGROUND": "1"})
    about = {"root": str(ROOT), "app": args.app, "arguments": rest, "started": int(time.time())}
    (FOLDER / f"{name}.json").write_text(json.dumps(about))
    until = time.monotonic() + READY_S
    try:
        while True:
            if app.poll() is not None:
                raise Problem(f"{args.app} didn't start: " + (log.read_text(errors="replace").strip() or f"exit {app.returncode}"))
            try:
                line = Line(name)
                break
            except OSError:
                if time.monotonic() > until:
                    raise Problem(f"{args.app} didn't open its socket in {READY_S} s") from None
                time.sleep(0.01)
    except BaseException:
        app.kill()
        app.wait()
        forget(name)
        raise
    try:
        line.ask("wait")
    except Problem as why:
        if app.poll() is not None:
            raise
        print(f"drive: {name} runs, but is {why}", file=sys.stderr)
    print(name)


def stop(names, everything):
    apps = running()
    if everything:
        names = mine(apps)
    elif not names:
        names = [chosen(None)]
    for name in names:
        if name not in apps:
            raise Problem(f"drive started no app called {name}")
        pid = alive(name)
        try:
            Line(name).ask("stop")
        except (Problem, OSError):
            pass
        until = time.monotonic() + STOP_S
        while alive(name) and time.monotonic() < until:
            time.sleep(0.01)
        # It holds the lock, so the number is still its own.
        if pid and alive(name) == pid:
            os.kill(pid, signal.SIGKILL)
            print(f"drive: {name} didn't stop by itself, so it was killed", file=sys.stderr)
            time.sleep(0.1)
        forget(name)
        print(f"{name} stopped")


def main():
    if len(sys.argv) < 2 or sys.argv[1] in ("help", "--help", "-h"):
        print(HELP, end="")
        return
    parser = argparse.ArgumentParser(prog="./b drive", add_help=False, allow_abbrev=False)
    parser.add_argument("--name", "-n")
    verb, words = sys.argv[1], sys.argv[2:]
    if verb == "start":
        parser.add_argument("app", choices=APPS)
        start(*parser.parse_known_args(words))
    elif verb == "box":
        parser.add_argument("folder")
        box(parser.parse_args(words).folder)
    elif verb == "tree":
        parser.add_argument("--json", action="store_true")
        parser.add_argument("--full", action="store_true")
        args = parser.parse_args(words)
        answer = line_to(args.name).ask("tree" + " json" * args.json + " full" * args.full)
        print(json.dumps(answer["windows"], ensure_ascii=False, indent=1) if args.json else answer["text"].rstrip("\n"))
    elif verb == "do":
        parser.add_argument("lines", nargs="+")
        args = parser.parse_args(words)
        line = line_to(args.name)
        for one in args.lines:
            try:
                answer = line.ask(f"do {one}")
            except Problem as why:
                raise Problem(f"{one}: {why}") from None
            if answer["text"]:
                print(f"{one}: {answer['text']}")
    elif verb == "shot":
        parser.add_argument("out")
        args = parser.parse_args(words)
        out = os.path.abspath(args.out if args.out.endswith(".png") else args.out + ".png")
        answer = line_to(args.name).ask(f"shot {out}")
        print(out + (f" ({answer['text']})" if answer["text"] else ""))
    elif verb == "wait":
        line_to(parser.parse_args(words).name).ask("wait")
    elif verb == "logs":
        name = parser.parse_args(words).name or chosen(None)
        try:
            sys.stdout.write((FOLDER / f"{name}.log").read_text(errors="replace"))
        except OSError:
            raise Problem(f"there are no logs of {name}") from None
    elif verb == "list":
        parser.parse_args(words)
        for name, about in running().items():
            where = "" if about.get("root") == str(ROOT) else f"  of {about.get('root')}"
            print(f"{name}  pid {alive(name)}  {about.get('app')} {' '.join(about.get('arguments', []))}{where}")
    elif verb == "stop":
        parser.add_argument("names", nargs="*")
        parser.add_argument("--all", action="store_true")
        args = parser.parse_args(words)
        stop(args.names + ([args.name] if args.name else []), args.all)
    else:
        raise Problem(f"{verb} is no command, see ./b drive help")


try:
    main()
except Problem as why:
    print(f"drive: {why}", file=sys.stderr)
    sys.exit(1)
except (BrokenPipeError, KeyboardInterrupt):
    sys.exit(1)
