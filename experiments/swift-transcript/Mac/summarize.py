#!/usr/bin/env python3
"""Validate the offscreen Mac comparison and emit nearest-rank percentiles."""
import argparse
import csv
import gzip
import io
import math
from pathlib import Path
import statistics
import sys

ENGINES = ("rust", "first", "swift")
ORDERS = ("012", "210", "120", "021", "201", "102")
WORK = ("scene", "index", "utf8", "rebuilt", "scans", "colored", "lines", "reused")
TIMES = ("parse_ns", "render_ns", "total_ns")
SCENES = {"local": 1200, "long": 40, "unicode": 40, "mixed": 100}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def order_at(number):
    return [ENGINES[int(i)] for i in ORDERS[(number - 1) % len(ORDERS)]]


def collect(results, inputs, rounds):
    require(rounds > 0 and rounds % 6 == 0, "Use complete cycles of all six engine orders")
    files = [(inputs / f"{engine}-check.csv").read_bytes() for engine in ENGINES]
    require(len(set(files)) == 1, "Different frame hashes or work counts")
    frames = list(csv.DictReader(io.StringIO(files[0].decode())))
    with gzip.GzipFile(results / "frames.csv.gz", "wb", mtime=0) as out:
        out.write(files[0])
    with gzip.GzipFile(results / "calls.csv.gz", "wb", mtime=0) as out:
        with io.TextIOWrapper(out, encoding="utf-8", newline="") as f:
            writer = csv.writer(f, lineterminator="\n")
            writer.writerow(("round", "order", "engine", *WORK, *TIMES))
            for number in range(1, rounds + 1):
                for position, engine in enumerate(order_at(number), start=1):
                    path = inputs / "samples" / f"{number}-{engine}.csv"
                    with path.open() as file:
                        calls = list(csv.DictReader(file))
                    require(len(calls) == len(frames), f"Incomplete run in {path.name}")
                    for row in calls:
                        require(row["sha256"] == "-", "Frame checks must be outside timing")
                        writer.writerow((number, position, engine, *(row[k] for k in WORK + TIMES)))


def read(results):
    with gzip.open(results / "frames.csv.gz", "rt") as file:
        frames = list(csv.DictReader(file))
    expected = [(s, i) for s, n in SCENES.items() for i in range(n)]
    require([(f["scene"], int(f["index"])) for f in frames] == expected, "Missing or reordered frames")
    for row in frames:
        require(len(bytes.fromhex(row["sha256"])) == 32, "Invalid frame digest")
        require(all(row[k] == "0" for k in TIMES), "Unexpected timing during validation")
    rows = {engine: [] for engine in ENGINES}
    with gzip.open(results / "calls.csv.gz", "rt") as file:
        total = 0
        for i, row in enumerate(csv.DictReader(file)):
            run, offset = divmod(i, len(frames))
            cycle, slot = divmod(run, len(ENGINES))
            engine = order_at(cycle + 1)[slot]
            require((int(row["round"]), int(row["order"]), row["engine"]) == (cycle + 1, slot + 1, engine),
                    f"Unexpected engine order on call {i}")
            require(all(row[k] == frames[offset][k] for k in WORK), f"Work mismatch on call {i}")
            times = [int(row[k]) for k in TIMES]
            require(min(times) > 0 and times[0] + times[1] == times[2], f"Invalid timing on call {i}")
            rows[engine].append((cycle, row["scene"], int(row["scans"]), *times))
            total += 1
    rounds, remainder = divmod(total, len(frames) * len(ENGINES))
    require(rounds > 0 and rounds % len(ORDERS) == 0 and remainder == 0, "Incomplete rotation")
    return rows, rounds


def summarize(results):
    data, rounds = read(results)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(("workload", "engine", "stage", "calls", "p50_us", "p95_us", "p99_us", "median_round_ms"))
    for scene in ("local", "scanned", "long", "unicode", "mixed"):
        for engine in ENGINES:
            selected = [r for r in data[engine]
                        if r[1] == scene or (scene == "scanned" and r[1] == "local" and r[2] > 0)]
            require(bool(selected), f"Empty workload {scene}")
            for column, field in enumerate(TIMES, start=3):
                samples = sorted(r[column] for r in selected)
                percentiles = [round(samples[math.ceil(len(samples) * p) - 1] / 1e3, 2) for p in (0.5, 0.95, 0.99)]
                totals = [0] * rounds
                for row in selected:
                    totals[row[0]] += row[column]
                writer.writerow((scene, engine, field[:-3], len(samples), *percentiles,
                                 round(statistics.median(totals) / 1e6, 3)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("results", type=Path)
    parser.add_argument("--collect", type=Path, help="Read a fresh run from this directory")
    parser.add_argument("--rounds", type=int, default=12)
    args = parser.parse_args()
    if args.collect:
        collect(args.results, args.collect, args.rounds)
    summarize(args.results)
