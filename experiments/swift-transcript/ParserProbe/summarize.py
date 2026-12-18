#!/usr/bin/env python3
"""Report per-group nearest-rank native parser latency, separately for matching projections."""
import argparse
import collections
import csv
import gzip
from pathlib import Path
import sys


def percentiles(values):
    values = sorted(values)
    return [values[(len(values) * q - 1) // 100] for q in (50, 95, 99)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("csv", type=Path)
    args = parser.parse_args()
    inputs = {}
    groups = collections.defaultdict(list)
    times = collections.defaultdict(list)
    opener = gzip.open if args.csv.suffix == ".gz" else open
    with opener(args.csv, "rt") as stream:
        for row in csv.DictReader(stream):
            name = row["id"]
            group, projection = row["group"], row["projection"]
            history = times[name]
            identity = tuple(v for k, v in row.items()
                             if k not in ("round", "first", "md4c_ns", "rune_ns"))
            if not history:
                groups[group].append(name)
                inputs[name] = (identity, projection, row["first"])
            original, _, first = inputs[name]
            if original != identity or int(row["round"]) != len(history):
                raise ValueError(f"Inconsistent input or round for {name}")
            if row["first"] not in ("md4c", "rune") or (first == row["first"]) != (len(history) % 2 == 0):
                raise ValueError(f"Unbalanced order for {name}")
            if projection not in ("matched", "rune_plus_lf", "different") or (
                    (row["md4c_digest"] == row["rune_digest"]) != (projection == "matched")):
                raise ValueError(f"Inconsistent projection for {name}")
            pair = int(row["md4c_ns"]), int(row["rune_ns"])
            if min(pair) < 0:
                raise ValueError(f"Negative timing for {name}")
            history.append(pair)
    if len(inputs) != 1481 or len({len(x) for x in times.values()}) != 1:
        raise ValueError("Incomplete corpus or rounds")
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["group", "scope", "inputs", "matched", "rune_plus_lf", "different", "pairs",
                  "md4c_p50_ns", "md4c_p95_ns", "md4c_p99_ns", "rune_p50_ns", "rune_p95_ns", "rune_p99_ns"])
    for group, names in sorted(groups.items()):
        matched = [n for n in names if inputs[n][1] == "matched"]
        scopes = [("all", names)]
        if matched and len(matched) != len(names):
            scopes.append(("matched", matched))
        for scope, items in scopes:
            counts = collections.Counter(inputs[n][1] for n in items)
            rows = [pair for n in items for pair in times[n]]
            a, b = zip(*rows)
            out.writerow([group, scope, len(items), counts["matched"], counts["rune_plus_lf"],
                          counts["different"], len(rows), *percentiles(a), *percentiles(b)])


if __name__ == "__main__":
    main()
