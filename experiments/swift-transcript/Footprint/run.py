#!/usr/bin/env python3
"""Measure engine-specific Release binaries in fresh macOS processes."""

import argparse
import csv
import json
from pathlib import Path
import subprocess
import sys
import tempfile


FAMILIES = {
    "markdown": ("MarkdownBlocks", "SwiftMarkdown"),
    "rune": ("RuneHighlights", "SwiftRune"),
}
SOURCE = Path(__file__).with_name("Probe.swift").resolve()


def objects(release, module):
    # SwiftBuild writes merged objects. Native SwiftPM writes one per file.
    merged = release / (module + ".o")
    if merged.exists():
        return [merged]
    files = sorted((release / (module + ".build")).glob("*.o"))
    if not files:
        raise SystemExit(f"No Release objects for {module} in {release}")
    return files


def build(release, scratch, flag, target):
    binary = scratch / flag
    # Apple Python can inject a Command Line Tools SDK different from SwiftPM's.
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    args = ["swiftc", "-sdk", sdk, "-swift-version", "6", "-O", "-target", target, "-D", flag,
            "-module-name", "ResourceProbe", "-I", release,
            "-Xlinker", "-dead_strip", "-Xlinker", "-S", "-Xlinker", "-x"]
    if (release / "Modules").is_dir():
        args += ["-I", release / "Modules"]
    if flag == "MarkdownBlocks":
        maps = [release / "CMD4C.build/module.modulemap",
                release.parent.parent / "Intermediates.noindex/GeneratedModuleMaps/CMD4C.modulemap"]
        module_map = next((path for path in maps if path.is_file()), None)
        if not module_map:
            raise SystemExit("Missing CMD4C module map. Build the Bench package first.")
        args += ["-Xcc", "-fmodule-map-file=" + str(module_map), *objects(release, "CMD4C")]
    if flag != "Host":
        args += objects(release, "Corpus" if flag == "Export" else flag)
    subprocess.run([*args, SOURCE, "-o", binary], check=True)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path, help="Bench SwiftPM Release bin directory")
    parser.add_argument("library", type=Path, help="Trusted absolute path to libRuneHighlights.dylib")
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--family", choices=FAMILIES)
    parser.add_argument("--groups", nargs="+", default=["reply", "32k", "long"])
    parser.add_argument("--ids", type=Path, help="Only include the sample IDs listed in this file, one per line")
    opts = parser.parse_args()
    if opts.repeats < 1:
        parser.error("--repeats must be positive")
    release = opts.release.resolve()
    families = [opts.family] if opts.family else list(FAMILIES)
    if "rune" in families and (not opts.library.is_absolute() or not opts.library.is_file()
                               or opts.library.name != "libRuneHighlights.dylib"):
        parser.error("Expected an absolute path to a built libRuneHighlights.dylib")
    ids = set(opts.ids.read_text().splitlines()) if opts.ids else None
    info = json.loads(subprocess.check_output(["swiftc", "-print-target-info"]))
    target = info["target"]["unversionedTriple"] + "15.0"
    with tempfile.TemporaryDirectory(prefix="swift-transcript-") as directory:
        scratch = Path(directory)
        host_bytes = build(release, scratch, "Host", target).stat().st_size
        export = build(release, scratch, "Export", target)
        fixtures = json.loads(subprocess.check_output([export]))
        probes = {name: build(release, scratch, name, target)
                  for family in families for name in FAMILIES[family]}
        out = csv.writer(sys.stdout, lineterminator="\n")
        out.writerow(["family", "group", "repeat", "order", "engine", "inputs", "utf8_bytes",
                      "host_bytes", "probe_bytes", "dylib_bytes", "units",
                      *[stage + "_" + metric for stage in ("before", "ready", "warm", "held", "released")
                        for metric in ("blocks", "bytes", "peak_rss_bytes")]])
        for family in families:
            for group in opts.groups:
                inputs = [row for row in fixtures if row["group"] == group
                          and ("language" in row) == (family == "rune")
                          and (ids is None or row["id"] in ids)]
                if not inputs:
                    parser.error(f"No inputs for {family} {group}")
                payload = json.dumps(inputs, ensure_ascii=False).encode()
                size = sum(len(row["source"].encode()) for row in inputs)
                for repeat in range(opts.repeats):
                    names = FAMILIES[family]
                    for order, name in enumerate(reversed(names) if repeat % 2 else names):
                        binary = probes[name]
                        library = [opts.library] if name == "RuneHighlights" else []
                        values = subprocess.check_output([binary, *library], input=payload)
                        metrics = list(map(int, values.split(b",")))
                        if len(metrics) != 16:
                            raise SystemExit(f"Unexpected output from {name}")
                        out.writerow([family, group, repeat, order, name, len(inputs), size,
                                      host_bytes, binary.stat().st_size,
                                      opts.library.stat().st_size if library else 0, *metrics])


if __name__ == "__main__":
    main()
