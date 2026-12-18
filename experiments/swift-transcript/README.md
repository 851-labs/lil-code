# Native Swift transcript experiments

This lab is separate from the app and Playground. The Mac packages remain the
reference for structured display output. No default engine changes here.

## Prepare the comparisons

Run from this directory on macOS 15 or later with Xcode, Python 3.9+ and a Rust
toolchain supporting edition 2024.

```sh
scratch=$(mktemp -d)
Scripts/baselines "$scratch"
lib="$scratch/reference/RuneHighlights/.build/native/libRuneHighlights.dylib"
python3 Specs/fetch.py > "$scratch/specs.jsonl"
```

The setup checks the checkout against MarkdownBlocks at 7279ef5 and
RuneHighlights at 6328883. It exports the latter into scratch and runs its
checksum-pinned developer build there. See [spec inputs](Specs/README.md) for
versions and licensing. Both steps may download public sources.

For machines shared with the Playground measurement, export
`TRANSCRIPT_WINDOW_MARKER` pointing at its activity file. Wrap a timed command
with `Scripts/isolated.py`. It defers on a marker younger than five minutes,
checks every 50 ms while running and discards buffered stdout on detected
overlap (exit 75). Redirect to a new scratch file. Keep output only on success.

## Build the Swift candidates

Generate the Swift lexers before the first build. See [Rune.md](Rune.md) to
skip the Rust reference build when only the Swift targets are needed.

```sh
python3 -B Generation/generate.py "$scratch/reference/RuneHighlights"
swift test -c release --scratch-path "$scratch/test"
```

[SwiftMarkdown](Markdown.md) and [SwiftRune](Rune.md) have no external engine
dependencies. Only the comparison tools load the native references.

## Check and measure

The [corpus](Corpus.md) includes 266 snapshots with a pinned digest.
Build the benchmark separately to keep its dependencies out of the two candidates.

```sh
swift build --package-path Bench -c release --scratch-path "$scratch/bench"
bin=$(swift build --package-path Bench -c release --scratch-path "$scratch/bench" --show-bin-path)
python3 Specs/noise.py > "$scratch/noise.jsonl"
cat "$scratch/specs.jsonl" "$scratch/noise.jsonl" | "$bin/CompareMarkdown" > "$scratch/markdown.json"
"$bin/CheckRune" "$lib" > "$scratch/rune.json"
Scripts/isolated.py "$bin/Measure" "$lib" 100 > "$scratch/pairs.csv"
Scripts/isolated.py python3 Footprint/run.py "$bin" "$lib" > "$scratch/footprint.csv"
```

CompareMarkdown reports exact text bytes, ordered structural and inline metadata
and valid UTF-16 ranges. Pass `--debug` for human-readable differences on stderr.
It also tries all proper nonempty Unicode scalar prefixes once per distinct full
spec input, and two sets of malformed cases. Seed 100 was used in development.
CheckRune compares the ordered names and ranges, including the input size guard,
aliases, random fragments and version-pinned language inventory. A missing
or unexpected reference library is an error. Pass only the trusted scratch build.

Measure checks the entire timed corpus before starting the clock. It aborts on a
display mismatch, missing expected captures, failed parse or thrown error. Five
warmup passes precede alternating paired observations. Wall time includes
result creation and release, with output formatting outside the timed regions.
Each pass walks the corpus in order, preserving growing prefixes and alternating
which engine goes first for each pair across rounds. See [footprint](Footprint/README.md)
for the separate resource measurement.
