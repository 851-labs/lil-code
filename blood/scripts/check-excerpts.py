#!/usr/bin/env python3
"""Type-checks the code that Pixelbook shows under its examples, in a workspace of its own in build/."""
import os, pathlib, re, shutil, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
work = root / "build" / "excerpts"

PACKAGE = """Package {
    name: "excerpts"
    deps: [Dep { name: "objc", allow_ffi: true }, Dep { name: "mac", allow_ffi: true }, Dep { name: "kit", allow_ffi: true }]
    ffi: Ffi {}
}
"""


def wrapped(namespace, code):
    """Puts the statements in a function. The helper functions below them stay outside."""
    statements, functions = re.match(r"(.*?)(^fn .*|\Z)", code, re.S | re.M).groups()
    statements = re.sub(r"^", "    ", statements, flags=re.M)
    return f"namespace {namespace}\n\npub fn show() needs {{ mac.UI }} {{\n{statements}\n}}\n{functions}"


def main():
    listing = subprocess.run([root / "b", "pixelbook", "--code"], capture_output=True, text=True, check=True).stdout
    shutil.rmtree(work, ignore_errors=True)
    (work / "excerpts").mkdir(parents=True)
    for package in ["objc", "mac", "kit"]:
        shutil.copytree(root / "pkg" / package, work / package)
    toolchain = re.search(r'toolchain: ".*?"', (root / "workspace.blood").read_text()).group()
    (work / "workspace.blood").write_text(f'Workspace {{\n    members: ["objc", "mac", "kit", "excerpts"]\n    {toolchain}\n}}\n')
    (work / "excerpts" / "package.blood").write_text(PACKAGE)
    excerpts = re.split(r"^// ", listing, flags=re.M)[1:]
    for excerpt in excerpts:
        title, code = excerpt.split("\n", 1)
        name = re.sub(r"\W+", "_", title.lower())
        folder = work / "excerpts" / name
        folder.mkdir()
        (folder / f"{name}.blood").write_text(wrapped(f"excerpts.{name}", code))
    print(f"{len(excerpts)} excerpts")
    blood = re.search(r'blood="\$root/(.*?)"', (root / "b").read_text()).group(1)
    environment = dict(os.environ, HOME=str(root / ".toolchain" / "home"), BLOOD_TOOLCHAIN="local")
    sys.exit(subprocess.run([root / blood, "check"], cwd=work, env=environment).returncode)


main()
