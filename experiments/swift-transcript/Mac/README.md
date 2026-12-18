# SourceHighlights in the Mac transcript renderer

The Mac app and Playground now use [SourceHighlights](../../../macos/Packages/SourceHighlights).
The app uses file labels for selectable code rows. It also colors code
in raw streamed replies using the embedded languages in Pierre's Markdown
lexer. It keeps the original prose and fence markers selectable. Playground
passes fence tags to the renderer as rows become visible. Both link generated
Swift from Pierre 0.7.0. Neither app bundles Rust or runs WebAssembly.

On an M4 Max, the final renderer took **30.5% less time** at the median
for the ordinary stream than the original Rust-backed renderer. The first
Swift integration by itself was roughly even on that stream. The largest
improvement came from keeping display strings in native UTF-8 through
prefix checks, line indexing and scanning. This preserves exact UTF-16
coordinates for selection and color application.

## What changed

| Version | Source | Work |
| --- | --- | --- |
| Rust | [22e47dd](https://github.com/851-labs/lil-code/commit/22e47dd16d75fc9825028c7a1e35f477e45dd332) | Rune native library and the original display path |
| First Swift | [c41881e](https://github.com/851-labs/lil-code/commit/c41881e14a6d7d04af1a06bf8d0186228cfbcd10) | SourceHighlights, compact typed spans and precomputed color roles |
| Final Swift | [57bb41a](https://github.com/851-labs/lil-code/commit/57bb41afe2cf45f85fcb849fd823a03f8cccafd7) | Same scanner with byte comparisons, native block slices and UTF-16 line positions computed from UTF-8 |

All paths parse the entire current snapshot with the same MarkdownBlocks
package. They compare block metadata and inline spans before reusing rows.
The new prefix comparison stops at a complete scalar. Comparing normalized
Swift strings alone could reuse an old row with different UTF-16 offsets.

## Measured time per update

Each cell shows p50 / p95 / p99 in **milliseconds**, rounded to two decimals.
The interval starts with a prepared source string and ends when the offscreen
bitmap is ready. Lower is faster.

| Workload | Rust | First Swift | Final Swift |
| --- | --- | --- | --- |
| Local stream | 1.34 / 2.06 / 2.28 | 1.35 / 2.08 / 2.57 | 0.93 / 1.28 / 1.70 |
| Stream updates with a scan | 1.44 / 2.13 / 2.35 | 1.45 / 2.15 / 2.63 | 1.02 / 1.32 / 1.85 |
| Long Swift fence | 16.36 / 17.26 / 18.06 | 15.54 / 16.26 / 18.24 | 5.58 / 6.02 / 6.85 |
| Long Unicode fence | 31.24 / 33.64 / 47.44 | 29.51 / 30.57 / 32.51 | 7.26 / 7.83 / 8.46 |
| Mixed fences | 0.89 / 1.15 / 4.98 | 0.90 / 1.13 / 1.76 | 0.59 / 0.78 / 1.17 |

For each of the four complete workloads the final version took less
total time than both earlier versions in all 12 rounds. For the subset
of stream updates with a scan, it beat Rust in all 12 rounds and the
first Swift build in 11. In round 10 the first Swift build took 760.54 ms
for those 519 updates and the final build took 766.23 ms.

An independent clean rebuild ran all six build orders once. It reproduced
all 1,380 bitmap digests, work counts and index checks. The final build
had the lowest median in each row again. The table and linked timings
above use only the original 12 rounds.

Tail estimates vary with system activity. On the ordinary stream the
final p99 for the render stage alone rose from 1.10 to 1.36 ms against Rust,
even as the p99 for the whole update fell. The [stage summary](results/summary.csv) distinguishes
reply replacement (parse, comparison and indexing) from rendering
(scanning mounted rows, layout and painting). Percentiles of separate
stages do not add up to percentiles of the whole.

These timings exclude source creation, loading the initial history,
verification, writing results, Metal submission, display presentation
and user input. They describe the virtualized Playground renderer.
The main app's selectable AppKit rows have [file](../../../macos/Tests/LilCodeTests/CodeHighlightTests.swift)
and [reply tests](../../../macos/Tests/LilCodeTests/ReplyHighlightTests.swift).
The support for fences in raw replies came after these timings. It leaves
the measured Playground code unchanged.
See the [scanner comparison](../V2/results/README.md) for the isolated
engine costs and the development-time tradeoffs.

## Work and checks

- The [probe](main.swift) uses the real Playground fixtures, 10,000 history
  rows, dark appearance, a 704 × 476 point viewport at 2× and 108 points
  of overscan. The previous buffer stays alive for raster reuse. The
  workload uses no provider connections or personal conversations.
- Each process warms 80 local updates and four changes before each long
  fence. The local stream grows by 64 bytes for 1,200 revisions. The 519
  revisions with a syntax scan form the second row of the table.
- Each unfinished long fence has 10,000 lines followed by a changing
  line, with 40 revisions. The Unicode fixture includes CJK text, emoji
  and combining marks. The mixed case changes the first heading of a
  document containing 100 fences in five languages for 100 revisions.
  It exercises indexing and recycling. Only six mounted fences need
  scanning across the whole mixed sequence.
- The separate check compares full reply reconstruction, rendering counters
  and SHA-256 hashes of every bitmap. All three produced the same [1,380
  frame records](results/frames.csv.gz). During timing each frame's work
  counters must still match. All six orders of the three versions run
  twice. The [49,680 calls](results/calls.csv.gz) include individual
  nanosecond readings. Quantiles use nearest rank across calls.
- A separate [index check](CheckIndex.swift) compared reused rows against
  fresh rebuilds and exact Foundation slices. It checked UTF-16 line ranges
  too. The [counts](results/index.txt) cover 106,448 snapshots, including
  CommonMark and GFM examples, growing prefixes and seeded malformed inputs.
  This tests the renderer against MarkdownBlocks. For the origins and terms
  of the external inputs see [the specification notes](../Specs/README.md).

## Reproduce

The recorded runs used macOS 27.2.1, Apple M4 Max (14 CPU cores), Xcode
27.3 and Swift 6.4.4. Run from this directory. The summary needs only
Python 3.9 or later.

```sh
python3 -B summarize.py results | diff -u results/summary.csv -
```

For the end-to-end run use Apple silicon with a graphical Mac session,
Swift Build as shipped with that Xcode, a checkout with all three revisions,
and network access to the verified public inputs. Only the Rust baseline
needs Cargo with Rust 2024 support. The runner builds in an empty scratch
directory, tests the optimized package and checks all versions before
timing. Set `TRANSCRIPT_WINDOW_MARKER` when sharing a machine with window
measurements. The [guard](../Scripts/isolated.py) defers on a fresh marker
and discards and retries interrupted measurements.

```sh
scratch=$(mktemp -d)
./reproduce "$scratch" 12
cat "$scratch/results/summary.csv"
```
