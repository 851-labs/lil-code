# Swift transcript results on Apple M4 Max

These are the frozen 923e563 results. See the [separate follow-up](corrected/README.md)
for the corrected parser, fresh malformed inputs and a new 100-round run.

The two Swift candidates and the reference engines processed the same
[266 snapshots](../Corpus.md). All 152 Markdown documents, all 114 standalone
code inputs and the combined Markdown plus fenced code displays matched
before timing. This includes byte-identical display text, ordered blocks,
lists, task state, table cells, inline styles, destinations, UTF-16 ranges,
and fence captures at their global display offsets. Seven code inputs are
plain, unknown or disabled controls. The [summary](summary.csv) keeps them separate.

## Recommendation

**SwiftRune is worth an opt-in integration trial.** On the five 128 KiB code
samples its median time went from 1.66 ms to 0.84 ms for public captures, or
0.99 ms when Swift also stored every name and range in the original layout.
All five languages improved in both tests. With the compact API the process
held 3.24 MB of additional live data for those results versus 7.31 MB for
RuneHighlights. The tiny named samples took 1.00 µs versus 0.75 µs. Warm
storage on short replies also grew, from 141 kB to 300 kB. Check the
different exhaustion behavior and broader inputs before switching defaults.

SwiftRune builds without Rust and ships without a separate native library.
Those packaging benefits are independent of execution speed. Developers
still need Python and the verified 111 MiB Rune archive to regenerate about
4.8 MB of Swift across 182,030 lines. Updating the pinned translator, compiler
cost and carrying the required notices are real maintenance costs.

**Keep MarkdownBlocks with MD4C as the default.** SwiftMarkdown built the
display document for long open fences in 0.33 ms versus 0.76 ms. The
benefit shrank on streamed prefixes and varied by structure. In the full
pipeline, 64 nested quotes took 47.96 µs versus 2.71 µs and unmatched
delimiters took 139.29 µs versus 77.63 µs. The 12 differences on malformed
input and different resource limits matter for unfinished replies. Rune's
separate Rust Markdown parser also has different semantics. Its event probe
below gives no reason to choose it as a drop-in replacement.

**Together**, the Swift candidates took 52.46 µs at the median for ten
replies versus 65.33 µs for the original pair. The 95 streamed snapshots
tied at 6.42 µs. On five open fences the median fell from 5.51 ms to
4.18 ms, while p99 barely changed at 7.77 ms versus 7.73 ms. The Swift
pipeline took 30% longer at the median for the boundary cases and 12% longer
for stress inputs. These are measurements on a fixed corpus, with no
production changes or claims about the distribution of real chat traffic.

## Display-ready work

Each latency cell gives p50 / p95 / p99 in **microseconds per snapshot**.
Each input contributes 100 observations per engine after five warmup rounds.
The ratio divides the Swift median by the original median. Below 1 favors Swift.
Groups mix input sizes, languages and syntax. The stream rows include early
prefixes. Pooled medians can fall between clusters, especially for two
prose sizes. The individual 4 and 32 KiB prose pipeline medians were
9.25 and 68.17 µs for the original and 6.25 and 44.71 µs for Swift. Use
the per-ID command below to isolate a particular snapshot.

| Phase | Group | Inputs | Original µs | Swift µs | p50 ratio |
| --- | --- | ---: | ---: | ---: | ---: |
| document | reply | 10 | 13.00 / 26.25 / 27.88 | 8.62 / 14.04 / 16.54 | 0.66× |
| document | stream | 95 | 3.25 / 6.21 / 9.17 | 3.00 / 4.50 / 6.08 | 0.92× |
| document | long | 5 | 763.25 / 925.38 / 1,378.83 | 325.58 / 408.33 / 623.96 | 0.43× |
| document | prose | 2 | 21.08 / 71.71 / 92.92 | 14.00 / 52.62 / 56.58 | 0.66× |
| document | dense | 3 | 350.96 / 1,426.58 / 1,729.54 | 316.71 / 1,285.58 / 1,616.04 | 0.90× |
| document | stress | 6 | 56.50 / 205.88 / 225.33 | 56.04 / 142.12 / 153.67 | 0.99× |
| document | boundaries | 16 | 2.38 / 4.67 / 5.25 | 2.38 / 5.21 / 5.96 | 1.00× |
| document | tiny | 5 | 3.33 / 5.00 / 6.29 | 1.04 / 1.33 / 2.17 | 0.31× |
| captures | reply | 5 | 12.83 / 14.67 / 27.79 | 8.62 / 11.62 / 14.38 | 0.67× |
| captures | stream | 40 | 3.25 / 9.12 / 11.42 | 2.12 / 6.75 / 7.71 | 0.65× |
| captures | long | 5 | 1,660.79 / 2,118.50 / 2,655.46 | 841.25 / 1,285.00 / 1,749.25 | 0.51× |
| captures | stress | 15 | 9.75 / 104.54 / 125.58 | 6.62 / 55.38 / 60.75 | 0.68× |
| captures | broader | 22 | 1.58 / 2.62 / 3.92 | 1.12 / 1.83 / 2.75 | 0.71× |
| captures | tiny | 5 | 2.42 / 3.38 / 5.42 | 1.83 / 2.46 / 3.38 | 0.76× |
| captures | controls | 7 | 0.08 / 0.17 / 0.17 | 0.12 / 0.38 / 0.42 | 1.51× |
| named | reply | 5 | 8.92 / 10.54 / 19.04 | 6.71 / 9.00 / 17.08 | 0.75× |
| named | stream | 40 | 2.83 / 8.92 / 9.71 | 2.42 / 7.38 / 7.96 | 0.85× |
| named | long | 5 | 1,657.88 / 2,181.00 / 2,629.71 | 988.50 / 1,447.46 / 1,808.46 | 0.60× |
| named | stress | 15 | 8.50 / 103.88 / 119.83 | 6.42 / 61.58 / 67.88 | 0.76× |
| named | broader | 22 | 0.92 / 1.46 / 2.54 | 0.71 / 1.21 / 2.25 | 0.77× |
| named | tiny | 5 | 0.75 / 0.96 / 1.38 | 1.00 / 1.33 / 1.71 | 1.33× |
| named | controls | 7 | 0.08 / 0.08 / 0.12 | 0.12 / 0.25 / 0.29 | 1.51× |
| pipeline | reply | 10 | 65.33 / 102.58 / 128.29 | 52.46 / 82.67 / 120.33 | 0.80× |
| pipeline | stream | 95 | 6.42 / 33.88 / 52.92 | 6.42 / 28.79 / 43.38 | 1.00× |
| pipeline | long | 5 | 5,513.50 / 6,622.92 / 7,768.00 | 4,178.00 / 5,054.08 / 7,733.17 | 0.76× |
| pipeline | prose | 2 | 64.75 / 71.46 / 115.71 | 14.04 / 52.04 / 67.92 | 0.22× |
| pipeline | dense | 3 | 349.58 / 1,430.58 / 1,793.38 | 318.38 / 1,323.79 / 1,563.21 | 0.91× |
| pipeline | stress | 6 | 49.79 / 204.67 / 237.08 | 55.67 / 140.96 / 147.33 | 1.12× |
| pipeline | boundaries | 16 | 1.79 / 8.00 / 13.17 | 2.33 / 7.88 / 12.58 | 1.30× |
| pipeline | tiny | 5 | 3.21 / 5.25 / 11.08 | 2.79 / 4.58 / 6.58 | 0.87× |

The document phase includes UTF-16 ranges and presentation metadata.
The captures phase uses each highlighter's public API. Swift stores each span
in eight bytes with a kind indexing an immutable name table. The named phase additionally
materializes a 32-byte NSRange and String record in Swift to match the original
storage layout. The pipeline phase includes parsing, bridging the display
string to NSString, extracting tagged fences, highlighting, and materializing
globally positioned names and ranges. There is no layout, drawing or frame
scheduling. The measurements cannot establish a 120 Hz frame rate.

## Raw engine diagnostics

The parser and lexer rows in [summary.csv](summary.csv) deliberately omit ratios. The
parser diagnostic stops C MD4C at no-op callbacks. SwiftMarkdown fuses
parsing and display construction. The lexer diagnostic stops Rune at packed,
validated, typed UTF-8 triples. SwiftRune stops before line splitting and
conversion, with untyped runs still present. Those stages do different work.
The values below use the same microsecond percentiles as above.

| Phase | Group | Original µs | Swift µs |
| --- | --- | ---: | ---: |
| parser | reply | 6.58 / 19.62 / 22.79 | 13.04 / 36.04 / 40.83 |
| parser | long | 185.83 / 213.25 / 358.25 | 334.50 / 384.00 / 671.29 |
| lexer | reply | 13.21 / 17.25 / 25.50 | 7.42 / 12.33 / 13.62 |
| lexer | long | 1,264.58 / 1,657.21 / 2,414.33 | 486.17 / 861.38 / 1,363.00 |

## Correctness beyond the timed snapshots

- [Markdown comparison](markdown.json) matched all 652 CommonMark and 677 GFM
  examples, including all 28 GFM extension examples. The two suites share
  inputs. We checked 16,281 proper nonempty scalar prefixes of their 699
  distinct source strings. All matched. The comparison uses the Mac package's
  HTML-disabled display model. It does not test HTML spec conformance.
- All 3,838 structured combinations matched. Random malformed inputs found
  4 differences among 5,000 development cases and 8 among 5,000 held-out cases.
  The [12 differences](malformed.md) include delimiters crossing URL tails
  and interrupted nested fences. [Markdown.md](../Markdown.md) details budget and depth differences.
- [Rune comparison](rune.json) matched all 69,938 cases across 186 active
  languages, including 68,063 nonempty results, 1,873 empty results and two
  expected size errors. All 1,427,177 named ranges matched in order. The suite
  observed 65 of 74 named kinds. It checks all 447 catalog entries as tags
  and again with case changes and extra info. Coverage varies by language.
  [Rune.md](../Rune.md) details recursion, storage and exhaustion limits.

## Memory and packaging

Medians of five fresh processes holding all five long outputs in each family.
Binary bytes are incremental over the common stripped host, including the
native dylib when used. Warm live bytes include retained engine and runtime
state. Held blocks and bytes measure the increase over that warmed state.
These net counts exclude allocation churn. Peak RSS includes the process,
code and inputs. See [method](../Footprint/README.md),
[all groups](footprint-summary.csv) and [raw observations](footprint.csv).

| Engine | Binary bytes | Warm live bytes | Held blocks | Held bytes | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| MarkdownBlocks | 92,968 | 0 | 11 | 738,592 | 8.67 |
| SwiftMarkdown | 114,024 | 16 | 16 | 739,072 | 9.14 |
| RuneHighlights | 1,384,968 | 2,364,096 | 6 | 7,307,344 | 22.03 |
| SwiftRune | 1,216,288 | 758,816 | 6 | 3,244,112 | 12.95 |

## Separate native Markdown event probe

Both parsers consume full block and inline event streams on identical bytes.
They differ in HTML handling, autolinks, entity decoding, line endings and
event granularity. The [partial audit](../ParserProbe/README.md) matched
89 of 152 transcript projections directly. For 48 more, appending LF to the
Rune input in a separate diagnostic reconciled the fingerprints. That
includes all five long open fences. Fifteen transcript projections differed
otherwise. The audit matched 563/652 CommonMark and 581/677 GFM projections.
Fingerprint agreement is weaker than full display equality.

The following p50 / p95 / p99 values in microseconds include every input in
the indicated group. Use the [native summary](native-summary.csv) to isolate
matching projections where available. Treat rows with mismatches as descriptive
latencies only. These figures exclude Swift display construction entirely.

| Group | Direct matches | Extra LF reconciles | C MD4C µs | Rune Markdown µs |
| --- | ---: | ---: | ---: | ---: |
| 32k | 5/5 | 0 | 44.50 / 49.04 / 64.42 | 59.38 / 65.67 / 79.12 |
| 4k | 5/5 | 0 | 6.29 / 7.17 / 7.58 | 9.38 / 11.29 / 12.29 |
| dense | 3/3 | 0 | 150.21 / 603.42 / 627.67 | 322.96 / 1,339.58 / 1,429.12 |
| long | 0/5 | 5 | 171.71 / 189.33 / 205.00 | 217.88 / 244.12 / 277.38 |
| prose | 2/2 | 0 | 5.29 / 31.46 / 34.42 | 23.00 / 121.83 / 133.88 |
| reply | 5/10 | 0 | 4.50 / 9.96 / 13.42 | 7.96 / 16.38 / 20.04 |
| stream | 48/95 | 42 | 1.08 / 2.08 / 2.46 | 2.17 / 3.50 / 4.00 |
| stress | 5/6 | 0 | 12.62 / 128.79 / 141.00 | 61.42 / 82.38 / 92.88 |

## Reproduce

Reproduce this run at [b447c89](https://github.com/851-labs/lil-code/commit/b447c89f3ff2e1ac6d1782e4187115e78918cdce).
The candidate source was frozen at [923e563](https://github.com/851-labs/lil-code/commit/923e563a8c0137becbe4b0ed0360a8e98448a7b5)
with MarkdownBlocks 7279ef5 and RuneHighlights 6328883. The test machine
ran macOS 27.2.1 on Apple M4 Max, arm64, with 36 GiB of memory, Swift 6.4.4,
Apple Clang 21.0.0 and rustc 1.98.1. SwiftPM used Release mode. Each pair
alternated which engine went first across rounds. Data collection used
the Playground activity guard. The files contain 79,800 Swift versus
reference pairs, 148,100 native parser pairs and 60 footprint observations.
Background system load was uncontrolled.
Sub-microsecond observations are sensitive to timer resolution and overhead.

From the [experiment directory](../README.md), follow the setup notes for
the activity marker on shared machines. For a fresh build and run use
`Scripts/reproduce "$(mktemp -d)" 100`. To inspect the published samples
without rebuilding, run the following commands.

```sh
python3 Scripts/summarize.py results/pairs.csv.gz
python3 Scripts/summarize.py --by-id results/pairs.csv.gz
python3 Footprint/summarize.py results/footprint.csv
python3 ParserProbe/summarize.py results/native.csv.gz
```

[Raw paired Swift samples](pairs.csv.gz) and [raw native samples](native.csv.gz)
contain nanoseconds. The summaries use nearest-rank percentiles.
