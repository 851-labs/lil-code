#!/usr/bin/env python3
"""Development combinations for bare URLs, email, link labels and inline punctuation."""
import json
import random

generator = random.Random(90801)
fragments = [
    "abc", "x", "👑", "_", "_a_", "~", "****", "**", "*", "**b**", "\t", " ", "[a](b)", "/x",
    "\\*", "\\`", "<", "/", "-", "?", "?x=1&amp;", "&amp;", ";", "(", ")", "[", "]", "\n", "www.a.b",
    "<https://www.c.d>", "#", "`", "``", "@", "\0",
]
contexts = [
    "{}", "[{}](/dest)", "**{}**", "**see {}", "_{}", "{}(a)", "a {} ...", "*{}*", "~~{}~~",
    "~~ {}", "🐕{}", "See {}", r"\\{}",
]
hosts = [
    "https://example.net", "www.site.org", "ftp://x", "a@example.org", "http://a:44", "https://localhost",
]
for i in range(25_000):
    host = generator.choice(hosts)
    prefix = generator.choice(["", "/", "#", "?x=", "/p/"])
    tail = "".join(generator.choices(fragments, k=generator.randint(0, 7)))
    source = generator.choice(contexts).format(host + prefix + tail)
    print(json.dumps(dict(suite="links", section="urls", example=i, markdown=source)))
