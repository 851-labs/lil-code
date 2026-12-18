#!/usr/bin/env python3
"""Deterministic malformed inputs. Seed 100 used for tuning, 851 for separate evaluation."""
import json
import random

atoms = [
    "**", "_", "__", "~", "~~", "- ", "1. ", "# ", "[a]", "(b)", "[", "(", "]", ")", "*", "* ",
    "---", "<>", "\\", "@", "+ ", "> ", "#", "\t", "🌳", "🐈", "\0", "\r", "\n", "  ", " ", "abc",
    "https://example.net", "www.a.b", "|", "~~~", "`", "```",
]
for seed in (100, 851):
    generator = random.Random(seed)
    for i in range(5000):
        source = "".join(generator.choices(atoms, k=generator.randint(1, 24)))
        print(json.dumps(dict(suite=f"noise-{seed}", section="malformed", example=i, markdown=source)))
