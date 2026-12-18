#!/usr/bin/env python3
"""Deterministic malformed inputs. Defaults reproduce the two original suites."""
import argparse
import json
import random

atoms = [
    "**", "_", "__", "~", "~~", "- ", "1. ", "# ", "[a]", "(b)", "[", "(", "]", ")", "*", "* ",
    "---", "<>", "\\", "@", "+ ", "> ", "#", "\t", "🌳", "🐈", "\0", "\r", "\n", "  ", " ", "abc",
    "https://example.net", "www.a.b", "|", "~~~", "`", "```",
]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--seed", type=int, help="use a single different seed")
parser.add_argument("--count", type=int, default=5000, help="number of inputs per seed")
args = parser.parse_args()
if args.count <= 0:
    parser.error("count must be positive")

for seed in ((100, 851) if args.seed is None else (args.seed,)):
    generator = random.Random(seed)
    for i in range(args.count):
        source = "".join(generator.choices(atoms, k=generator.randint(1, 24)))
        print(json.dumps(dict(suite=f"noise-{seed}", section="malformed", example=i, markdown=source)))
