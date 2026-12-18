#!/usr/bin/env python3
"""Build the two native parsers in scratch and feed identical Markdown snapshots."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile


HERE = Path(__file__).resolve().parent
MD4C = HERE.parents[2] / "macos/Packages/MarkdownBlocks/Sources/CMD4C"
REV = "ebedb253f7053833a1dc6d0c00513977654bf944"


def verify(path, expected):
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise SystemExit(f"Unexpected SHA-256 for {path.name}")
    return data


def build(scratch, tmp):
    archive = scratch / "reference/RuneHighlights/.build/native" / (REV + ".tar.gz")
    verify(archive, "6c3fc68688c0019609224b012f4c2a4b4d686fbe286e45d1f84ce7292e4ba0f9")
    prefix = f"rune-{REV}/crates/rune-markdown/src/"
    with tarfile.open(archive) as tar:
        for member in tar:
            if member.isfile() and member.name.startswith(prefix):
                name = member.name[len(prefix):]
                if not re.fullmatch(r"(?:\w+/)*\w+\.rs(?:\.inc)?", name):
                    raise SystemExit(f"Unexpected source {name}")
                path = tmp / "src" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(tar.extractfile(member).read())
    (tmp / "md4c.h").write_bytes(verify(MD4C / "include/md4c.h",
        "1313c5dc17f058dc269a5c732e497705a14710f661df5fee1132c31c1135414a"))
    (tmp / "md4c.c").write_bytes(verify(MD4C / "md4c.c",
        "8dee7ac32e6c32e83b2bbebc52326bb2d58c8d266c5d63ade07638c93942bf2f"))

    def compile_tool(*args):
        subprocess.run(args, cwd=tmp, check=True)

    compile_tool("swiftc", "-O", HERE / "CorpusExport.swift",
                 *sorted((HERE.parent / "Sources/Corpus").glob("*.swift")), "-o", "export")
    compile_tool("clang", "-O3", "-std=c11", "-I.", "-c", "md4c.c", HERE / "sink.c")
    compile_tool("rustc", "--edition=2024", "-O", "--crate-type=rlib", "--crate-name=rune_markdown",
                 "src/lib.rs")
    compile_tool("rustc", "--edition=2024", "-O", "--extern", "rune_markdown=librune_markdown.rlib",
                 "-Clink-arg=md4c.o", "-Clink-arg=sink.o", HERE / "probe.rs", "-o", "probe")


def fixtures(scratch, tmp):
    output = subprocess.check_output([tmp / "export"])
    rows = [json.loads(line) for line in output.splitlines()]
    if len(rows) != 152:
        raise SystemExit("Unexpected Markdown corpus size")
    specs = verify(scratch / "specs.jsonl",
                   "fdd2380218240333d8d646403610d95a34c0a295c77195122e173eefea26362e")
    for line in specs.splitlines():
        obj = json.loads(line)
        rows.append(dict(id=f'{obj["suite"]}-{obj["example"]}', group=obj["suite"],
                         markdown=obj["markdown"]))
    result = bytearray()
    for row in rows:
        source = row["markdown"].encode()
        result += f'{row["id"]}\t{row["group"]}\t{len(source)}\n'.encode()
        result += source
    if hashlib.sha256(result).hexdigest() != "c4f73f0068720f890a7a9a4174a08f9012ca1400c11c30bf558bc251e616329d":
        raise SystemExit("Unexpected parser input digest")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scratch", type=Path)
    parser.add_argument("--rounds", type=int, default=100)
    args = parser.parse_args()
    if not 1 <= args.rounds <= 1000:
        parser.error("rounds must be in 1...1000")
    os.environ["MACOSX_DEPLOYMENT_TARGET"] = "15.0"
    os.environ["SDKROOT"] = subprocess.check_output(
        ["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    with tempfile.TemporaryDirectory(dir=args.scratch, prefix="parsers-") as path:
        tmp = Path(path).resolve()
        build(args.scratch, tmp)
        data = fixtures(args.scratch, tmp)
        subprocess.run([tmp / "probe", str(args.rounds)], input=data, check=True)


if __name__ == "__main__":
    main()
