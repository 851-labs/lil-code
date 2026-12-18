# Markdown comparison inputs

From the experiment directory, run with Python 3.8+, curl and network access.

~~~sh
scratch=$(mktemp -d)
python3 Specs/fetch.py > "$scratch/specs.jsonl"
shasum -a 256 "$scratch/specs.jsonl"
~~~

The expected JSON Lines digest is
`fdd2380218240333d8d646403610d95a34c0a295c77195122e173eefea26362e`.
The script verifies both source digests and all example numbers before printing.
Keep the downloaded inputs in scratch space. If an upstream digest changes,
verify the version and extraction before updating the pins.

Each record has a suite (`cm` or `gfm`), section, integer example number and
Markdown string. The two suites overlap heavily. Their 1,329 numbered examples
contain 699 distinct byte strings. Report results per suite. The GFM extension
sections cover 28 examples. The comparison measures agreement with the Mac
package's display model, which renders HTML literally. HTML conformance requires
a different test.

## Attribution

- [CommonMark 0.31.2](https://spec.commonmark.org/0.31.2/) by John MacFarlane.
  The script selects the Markdown inputs from all 652 examples in the published
  [JSON](https://spec.commonmark.org/0.31.2/spec.json).
- [GitHub Flavored Markdown 0.29-gfm](https://github.github.com/gfm/) by GitHub,
  based on CommonMark by John MacFarlane. The script extracts the Markdown
  column of all 677 numbered examples from the published HTML, removing space
  markers, restoring tabs and decoding HTML escapes once.

Both specifications are published under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/).
The extracted inputs retain that license. No specification examples or expected
HTML are included here.

## Additional original tests

`structured.py` forms 414 label combinations, 3,024 list and quote combinations
and 400 code fences. `noise.py` uses two fixed Python random seeds to mix
delimiters, malformed links, whitespace, emoji and NULs. Sections are reported
separately. The structured cases and seed 100 helped refine the parser. Seed
851 was left out of the original tuning. Both seeds informed the later fixes.
These tests measure behavior on constructed inputs.
The agreement rate does not estimate how often errors occur in conversations.

## Corrected parser

The differential [tests](../Bench/Tests/MarkdownParityTests) retain each of
the 12 original differences as a reduced example and a nearby control, and
cover related code spans, links, lists, fences, indentation and quotes.
[links.py](links.py) and [multiline.py](multiline.py) add 25,000 development
inputs each. All of these were available during tuning.

For a separate evaluation we froze the code at 7e01af5 before running
`python3 Specs/noise.py --seed 8514653 --count 25000`. This generates
25,000 new draws from the same distribution. Repeated strings are possible.
The JSON Lines file has SHA-256
`5e24c8aa63efe5c9f8b54828982781bb26e199daac3a47d77c45c9d5c3c9a542`.
The new seed gives evidence about this specific generator. It cannot
establish general Markdown conformance.
