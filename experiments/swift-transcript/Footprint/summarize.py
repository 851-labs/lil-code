#!/usr/bin/env python3
"""Summarize fresh-process measurements. Counts describe live storage, not allocation traffic."""
import collections
import csv
from statistics import median
import sys


def metrics(row):
    return (
        row["probe_bytes"] + row["dylib_bytes"] - row["host_bytes"],
        row["warm_bytes"] - row["before_bytes"],
        row["held_blocks"] - row["warm_blocks"],
        row["held_bytes"] - row["warm_bytes"],
        row["released_peak_rss_bytes"],
    )


def main(path):
    groups = collections.defaultdict(list)
    pairs = collections.defaultdict(dict)
    with open(path) as data:
        for row in csv.DictReader(data):
            family, group, engine = (row.pop(k) for k in ("family", "group", "engine"))
            values = {key: int(v) for key, v in row.items()}
            key = family, group, values["repeat"]
            order = values["order"]
            if order not in (0, 1) or order in pairs[key]:
                raise ValueError(f"Unexpected or duplicate measurement for {key}")
            pairs[key][order] = (values["inputs"], values["utf8_bytes"], values["units"])
            groups[family, group, engine].append(metrics(values))
    if not pairs or any(pair.get(0) != pair.get(1) for pair in pairs.values()):
        raise ValueError("Missing counterpart or different output counts")
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["family", "group", "engine", "processes", "incremental_binary_bytes",
                  "warm_state_bytes", "held_blocks", "held_bytes", "peak_rss_bytes"])
    for key, rows in sorted(groups.items()):
        out.writerow([*key, len(rows), *(median(values) for values in zip(*rows))])


if __name__ == "__main__":
    main(sys.argv[1])
