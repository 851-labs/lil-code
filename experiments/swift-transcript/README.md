# Native Swift transcript experiments

This lab is separate from the app and Playground. The Mac packages remain the
reference for structured display output. No default engine changes here.

For syntax highlighting, see [direct Swift V2](V2/README.md) and its
[comparison with Swift V1, Rust and WebAssembly](V2/results/README.md).
It generates native Swift from the verified Pierre module with no Rune
archive or Rust toolchain needed for that standalone package.

The [Mac integration comparison](Mac/README.md) follows the scanner into
the virtualized transcript renderer. It compares the Rust baseline, the
first Swift integration and the optimized display path on identical frames.

For Markdown, start with the [corrected Release comparison](results/corrected/README.md)
on Apple M4 Max. The [initial measurements](results/README.md) remain
available, including the separate native Rune Markdown probe. See the
[12 original Markdown differences and fixes](results/malformed.md).
Both reports identify the exact source and runner revisions.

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
The one-step runner retries interrupted measurements. For the untimed
`swift build` and `swift test` steps only, it suspends the child process tree
while the marker is fresh. Run actual timed executables directly through
the guard, outside SwiftPM.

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
python3 Specs/structured.py > "$scratch/structured.jsonl"
cat "$scratch/specs.jsonl" "$scratch/noise.jsonl" "$scratch/structured.jsonl" | "$bin/CompareMarkdown" > "$scratch/markdown.json"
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

For the full comparison in one step use `Scripts/reproduce "$(mktemp -d)" 100`.
Append `--swift-only` to run the Swift versus reference comparisons and
skip the separate Rust versus C Markdown event probe. Both modes still
prepare the native references. They run extra [differential tests](Bench/Tests/MarkdownParityTests)
in a separate SwiftPM build, include the [additional Markdown inputs](Specs/README.md#corrected-parser)
and measure a clean, non-testable Release build.
The runner leaves all artifacts and reference builds in scratch except for the
ignored generated Swift sources. Recompute group percentiles with
`python3 Scripts/summarize.py results/pairs.csv.gz`, or add `--by-id` for each
input separately. Use the path to your own results directory for fresh runs.

Raw measurements are diagnostic. In `parser` the C library runs with no-op
callbacks while SwiftMarkdown necessarily constructs its complete document.
In `lexer` the native bridge emits packed UTF-8 triples and Swift stops at its
internal runs. Their boundaries differ and the summary omits ratios for both.
The comparable phases are `document` for complete Markdown, `captures` for the
two public highlighter APIs, `named` for physically stored ranges and names
on both sides, and `pipeline` for Markdown plus fenced code sliced via NSString,
highlighted and rebased to global ranges. These timings exclude layout and paint.

The [native parser probe](ParserProbe/README.md) measures complete event iteration
for MD4C and Rune's separate Rust Markdown parser. It has a different output
contract and its own partial fingerprint audit. The one-step runner includes it.
