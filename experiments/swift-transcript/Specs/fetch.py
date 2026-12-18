#!/usr/bin/env python3
"""Emit pinned CommonMark and GFM inputs as JSON Lines. See README.md for attribution."""
import hashlib
import html
import json
import re
import subprocess


def fetch(url, digest):
    data = subprocess.check_output([
        "curl", "--disable", "--fail", "--silent", "--show-error", "--location",
        "--proto", "=https", "--retry", "3", "--connect-timeout", "10",
        "--max-time", "45", "--max-filesize", "2097152", url,
    ])
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"SHA-256 mismatch for {url}. Check the upstream version.")
    return data.decode("utf-8")


def gfm_examples(page):
    # Match only the numbered examples. The spec also has unnumbered Markdown snippets.
    pattern = re.compile(
        r'<a href="#TOC" class="toc-link"></a><span class="number">[\d.]+</span>([^\n]+)'
        r'|<div class="example" id="example-(\d+)">.*?'
        r'<pre><code class="language-markdown">(.*?)</code></pre>',
        re.DOTALL,
    )
    section = None
    for match in pattern.finditer(page):
        heading, number, content = match.groups()
        if heading:
            section = html.unescape(heading)
            continue
        body = content.replace('<span class="space"> </span>', " ").replace("→", "\t")
        if "<" in body or not section:
            raise ValueError(f"Unrecognized markup in GFM example {number}")
        yield dict(section=section, example=int(number), markdown=html.unescape(body))


def rows(suite, examples, count):
    if [item["example"] for item in examples] != list(range(1, count + 1)):
        raise ValueError(f"Unexpected example numbering for {suite}")
    return [
        dict(suite=suite, section=item["section"], example=item["example"], markdown=item["markdown"])
        for item in examples
    ]


def main():
    cm = fetch(
        "https://spec.commonmark.org/0.31.2/spec.json",
        "d431b29d97b6f73e69d547109cf5081578fac931e72afe95639ebe766c1b2a20",
    )
    gfm = fetch(
        "https://github.github.com/gfm/",
        "b153d814fdfc8624bb6da7449162c1cd707a637f7d1c1b636eb44b9cf63fa220",
    )
    examples = rows("cm", json.loads(cm), 652) + rows("gfm", list(gfm_examples(gfm)), 677)
    for item in examples:
        print(json.dumps(item, separators=(",", ":")))


if __name__ == "__main__":
    main()
