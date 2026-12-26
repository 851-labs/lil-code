#!/usr/bin/env python3
"""Times clean and incremental builds on a fresh copy of the sources, in about a minute: scripts/measure.py [runs]

An edit adds a new number to a section, so that the compiler sees new code and not only a new comment.
"""
import os, pathlib, shutil, statistics, subprocess, sys, tempfile, time

root = pathlib.Path(__file__).resolve().parent.parent
runs = int(sys.argv[1]) if len(sys.argv) > 1 else 3
toolchain = (root / ".toolchain").resolve()
compiler = subprocess.check_output(["sh", root / "scripts/toolchain.sh"], text=True).strip()
env = {**os.environ, "HOME": str(toolchain / "home"), "BLOOD_TOOLCHAIN": "local"}
release = ["build", "miso_ui.main", "-o", "gallery"]
dev = [*release[:-1], "gallery-dev", "--dev"]
image = ["build", "miso_ui.hot_reload", "--dev", "--emit", "dylib", "--state-type", "miso_ui.State", "-o", "image.dylib"]


def blood(folder, *arguments):
    start = time.perf_counter()
    result = subprocess.run([compiler, *arguments], cwd=folder, env=env, capture_output=True, text=True)
    elapsed = time.perf_counter() - start
    if result.returncode:
        sys.exit(f"{' '.join(arguments)} failed\n{result.stdout[-2000:]}{result.stderr[-2000:]}")
    return elapsed


def copy(folder):
    """A copy of the sources with a cache of its own, so that a clean build really is one."""
    code = pathlib.Path(folder, "code")
    shutil.copytree(root, code, ignore=shutil.ignore_patterns(".toolchain", "build"))
    env["BLOOD_CACHE_DIR"] = str(pathlib.Path(folder).resolve() / "cache")
    blood(code, "pkg", "fetch")
    return code


def report(name, times):
    print(f"{name:<36}{statistics.median(times):6.2f} s   ({min(times):.2f} to {max(times):.2f}, {len(times)} runs)", flush=True)


def edit(folder, file, number):
    path = pathlib.Path(folder, file)
    path.write_text(path.read_text() + f"\npub fn measured_edit_{number}() -> u64 {{ {number} }}\n")


print(f"load average {os.getloadavg()[0]:.0f} on {os.cpu_count()} cores")
times = []
for _ in range(2):
    with tempfile.TemporaryDirectory() as folder:
        times.append(blood(copy(folder), *release))
report("Clean build", times)

with tempfile.TemporaryDirectory() as folder:
    folder = copy(folder)
    for command in [["check"], release, dev, image]:
        blood(folder, *command)
    report("Build, nothing changed", [blood(folder, *release) for _ in range(runs)])
    for file in ["apps/miso-ui/sections/foundations/motion.blood", "pkg/kit/motion.blood"]:
        name = file.split("/")[1]
        for number, (what, command) in enumerate([("check", ["check"]), ("build", release), ("dev build", dev), ("hot image", image)]):
            times = []
            for run in range(runs):
                edit(folder, file, number * runs + run)
                times.append(blood(folder, *command))
            report(f"Edit in {name}, {what}", times)
