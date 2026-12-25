#!/usr/bin/env python3
"""Times the edit loop on a fresh copy of the committed sources: scripts/measure.py [runs]"""
import os, pathlib, statistics, subprocess, sys, tempfile, time

root = pathlib.Path(__file__).resolve().parent.parent
runs = int(sys.argv[1]) if len(sys.argv) > 1 else 5
toolchain = (root / ".toolchain").resolve()
env = {**os.environ, "HOME": str(toolchain / "home"), "BLOOD_TOOLCHAIN": "local"}


def blood(folder, *arguments):
    start = time.perf_counter()
    result = subprocess.run([toolchain / "0.0.21/blood", *arguments], cwd=folder, env=env, capture_output=True, text=True)
    elapsed = time.perf_counter() - start
    if result.returncode:
        sys.exit(f"{' '.join(arguments)} failed\n{result.stdout[-2000:]}{result.stderr[-2000:]}")
    return elapsed


def copy(folder):
    archive = subprocess.run(["git", "archive", "HEAD", "."], cwd=root, capture_output=True, check=True).stdout
    subprocess.run(["tar", "-x", "-C", folder], input=archive, check=True)


def report(name, times):
    print(f"{name:<34}{statistics.median(times):6.2f} s   ({min(times):.2f} to {max(times):.2f}, {len(times)} runs)")


def edit(folder, file, number):
    """Adds a function, so that the compiler sees new code and not only a new comment."""
    path = pathlib.Path(folder, file)
    path.write_text(path.read_text() + f"\npub fn measured_edit_{number}() -> u64 {{ {number} }}\n")


cold = {"Check, nothing cached": ["check"], "Build the app, nothing cached": ["build", "app.main", "-o", "app.out"]}
for name, command in cold.items():
    times = []
    for _ in range(min(runs, 3)):
        with tempfile.TemporaryDirectory() as folder:
            copy(folder)
            times.append(blood(folder, *command))
    report(name, times)

with tempfile.TemporaryDirectory() as folder:
    copy(folder)
    build = ["build", "app.main", "-o", "app.out"]
    blood(folder, "check"), blood(folder, *build)
    report("Check, nothing changed", [blood(folder, "check") for _ in range(runs)])
    for file in ["pkg/kit/panes/surface.blood", "apps/lil-code/main.blood"]:
        checks, builds = [], []
        for number in range(runs):
            edit(folder, file, number)
            checks.append(blood(folder, "check"))
            builds.append(blood(folder, *build))
        report(f"Check after editing {pathlib.Path(file).parts[1]}", checks)
        report(f"Then build the app", builds)
