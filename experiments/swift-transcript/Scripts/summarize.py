#!/usr/bin/env python3
"""Validate paired rounds and summarize the raw CSV. All durations are nanoseconds."""
import argparse
import collections
import csv
import gzip
import sys
from pathlib import Path


def percentiles(values):
    ordered = sorted(values)
    return [ordered[(q * len(ordered) - 1) // 100] for q in (50, 95, 99)]


def read(path):
    samples = collections.defaultdict(list)
    signatures = {}
    opener = gzip.open if path.suffix == ".gz" else open
    with opener(path, "rt") as stream:
        for row in csv.DictReader(stream):
            key = row["phase"], row["id"]
            sig = row["group"], int(row["bytes"]), int(row["units"])
            if signatures.setdefault(key, sig) != sig:
                raise ValueError(f"Changed input or output count for {key}")
            history = samples[key]
            if int(row["round"]) != len(history) or row["first"] not in ("swift", "original"):
                raise ValueError(f"Invalid round or order for {key}")
            if history and history[-1][2] == row["first"]:
                raise ValueError(f"Order failed to alternate for {key}")
            original, swift = int(row["original_ns"]), int(row["swift_ns"])
            if min(original, swift) < 0:
                raise ValueError(f"Negative duration for {key}")
            history.append((original, swift, row["first"]))
    if len({len(history) for history in samples.values()}) != 1:
        raise ValueError("Empty or incomplete rounds")
    phases = collections.defaultdict(set)
    for phase, name in samples:
        phases[phase].add(name)
    if not (phases["document"] == phases["pipeline"] == phases["parser"]
            and phases["captures"] == phases["lexer"] == phases["named"]
            and len(phases["document"]) == 152 and len(phases["captures"]) == 114):
        raise ValueError("Incomplete corpus")
    return signatures, samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    parser.add_argument("--by-id", action="store_true", help="summarize each snapshot individually")
    args = parser.parse_args()
    signatures, samples = read(args.csv)
    groups = collections.defaultdict(list)
    for phase, name in samples:
        group = name if args.by_id else signatures[phase, name][0]
        groups[phase, group].append(name)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["phase", "id" if args.by_id else "group", "inputs", "pairs", "bytes_per_round",
                     "original_p50", "original_p95", "original_p99", "swift_p50", "swift_p95", "swift_p99",
                     "swift_over_original_p50"])
    for (phase, group), names in sorted(groups.items()):
        rows = [r for name in names for r in samples[phase, name]]
        size = sum(signatures[phase, name][1] for name in names)
        a, b, _ = zip(*rows)
        left, right = percentiles(a), percentiles(b)
        # Diagnostic boundaries differ. Never compute a speed ratio for raw stages.
        ratio = "" if phase in ("parser", "lexer") or not left[0] else f"{right[0] / left[0]:.3f}"
        writer.writerow([phase, group, len(names), len(rows), size, *left, *right, ratio])


if __name__ == "__main__":
    main()
