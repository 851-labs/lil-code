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
