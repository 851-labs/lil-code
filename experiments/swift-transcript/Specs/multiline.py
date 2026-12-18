#!/usr/bin/env python3
"""Exercise line breaks and padding around backticks using fixed development inputs."""
import json
import random

atoms = [
    "a", "🍏", " ", "\t", "\n", "  \n", " \n", "\t\n", "\n\t", "\n\n", "\\*", "\\", "\r\n",
    "**", "`", "``", "<", "[", "]", "_", "//", "#", "~", "\0",
]
generator = random.Random(40340)
for i in range(25_000):
    ticks = "`" * generator.randint(1, 3)
    contents = "".join(generator.choices(atoms, k=generator.randint(0, 10)))
    suffix = "".join(generator.choices(atoms, k=generator.randint(0, 4)))
    source = "test " + ticks + contents + ticks + suffix
    print(json.dumps(dict(suite="multiline", section="stress", example=i, markdown=source)))
