# Corrected Swift transcript comparison

[7e01af5acaa1b41c92acad7169bcd6034dd38b66](https://github.com/851-labs/lil-code/commit/7e01af5acaa1b41c92acad7169bcd6034dd38b66)
is the measured candidate. This run follows [the original comparison](../README.md).
The [original 12 differences](../malformed.md) and the measurements of 923e563
are preserved. Only the Swift Markdown candidate changed. The Rune generator,
highlighter, corpus, comparator and timing code are unchanged.

**Keep the current defaults and evaluate SwiftRune first in an opt-in test.**
Storing full names and UTF-16 ranges for long code took 0.97 ms
at the median versus 1.62 ms. The compact public API held 3.24 MB versus
7.31 MB for the five long outputs. The smallest named samples were slower
and [resource exhaustion](../../Rune.md) has different behavior. The Swift
candidate avoids a separate native library. Its pinned code generation
and compile cost remain separate considerations.

**Keep the Swift Markdown parser experimental.** The corrected build
closed all 12 original gaps, but the new seed exposed three more cases.
Its [resource limits](../../Markdown.md) also differ from MarkdownBlocks.
The full Swift pipeline reduced median time by 19% for replies and 24%
for the long fences. The 95 streamed snapshots were close at 6.21 versus
6.38 µs. The boundary group regressed from 1.79 to 2.50 µs. The 64-level
quote that took 47.96 µs in the original Swift run now took 2.96 µs versus
2.58 µs for the reference. Unmatched delimiters remained expensive, and the
dense 128 KiB document had higher p99 despite a lower median.

## Parity and remaining differences

All [266 timed inputs](../../Corpus.md) passed the output checks, including
global UTF-16 ranges and capture names for fenced code. [SwiftRune](rune.json)
matched 69,938 cases and 1,427,177 named ranges. The suite exercised all
186 active languages and observed 65 of 74 named kinds.

[SwiftMarkdown](markdown.json) matched the reference display for 652 CommonMark
and 677 GFM examples, 16,281 nonempty proper prefixes, 3,838 structured cases
and 152 transcript documents. This does not establish HTML conformance.
The 10,000 original malformed inputs, 25,000 link cases and 25,000 multiline
code cases now all match. Those sets informed development.

**The new seed found 3 differences in 25,000 cases.** The same cases produced
[32 differences on 923e563](initial-fresh.json) in a separate correctness
check. All three were among those 32. The inputs were generated after the
corrected candidate was frozen. They cover the same distribution of
synthetic punctuation and whitespace. They do not predict real-world rates.

| Case | Difference from MarkdownBlocks |
| --- | --- |
| 6654 | Two tabs precede a line inside a list. Swift ends the paragraph early and exposes the backticks of a multiline code span. |
| 13427 | After a nested quote and list containing a tab, the text is identical. Swift keeps the following address inside two list levels and a quote. |
| 13523 | An indented continuation in a quoted list is followed by a less indented line. Swift starts a second paragraph where MarkdownBlocks inserts a space. |

## Display-ready latency

Within this run, each cell is **p50 / p95 / p99 in microseconds**. Ratios
divide the Swift median by the original median. Below 1 favors Swift.
Document includes all Markdown display metadata. Captures compares the
public APIs. Named also stores the same range and name fields in each
record. Pipeline parses, slices and highlights fences, then stores captures
at global display positions. Layout and drawing are outside the measurement.

| Output | Workload | Inputs | Original µs | Swift µs | Ratio |
| --- | --- | ---: | ---: | ---: | ---: |
| document | reply | 10 | 12.79 / 26.33 / 32.96 | 8.46 / 13.75 / 15.42 | 0.66× |
| document | stream | 95 | 3.25 / 6.25 / 10.50 | 2.96 / 4.50 / 6.08 | 0.91× |
| document | long | 5 | 751.33 / 925.21 / 2,223.08 | 315.00 / 353.88 / 610.46 | 0.42× |
| document | dense | 3 | 347.25 / 1,413.46 / 1,920.17 | 321.08 / 1,321.21 / 1,555.04 | 0.93× |
| document | boundaries | 16 | 2.38 / 4.42 / 5.17 | 2.54 / 5.38 / 6.00 | 1.07× |
| document | stress | 6 | 54.83 / 202.58 / 224.54 | 55.21 / 139.54 / 155.83 | 1.01× |
| captures | reply | 5 | 12.62 / 14.71 / 22.88 | 8.75 / 11.62 / 18.38 | 0.69× |
| captures | stream | 40 | 3.12 / 9.08 / 11.83 | 2.38 / 6.79 / 8.21 | 0.76× |
| captures | long | 5 | 1,626.04 / 2,090.04 / 3,233.38 | 828.71 / 1,242.46 / 1,800.58 | 0.51× |
| named | tiny | 5 | 0.75 / 1.08 / 1.38 | 1.00 / 1.38 / 1.71 | 1.33× |
| named | reply | 5 | 8.92 / 10.58 / 21.71 | 6.62 / 9.17 / 15.21 | 0.74× |
| named | stream | 40 | 2.79 / 8.88 / 10.08 | 2.46 / 7.38 / 7.92 | 0.88× |
| named | long | 5 | 1,624.54 / 2,115.17 / 5,409.58 | 973.71 / 1,380.25 / 2,521.54 | 0.60× |
| named | stress | 15 | 8.46 / 103.04 / 111.54 | 6.25 / 61.12 / 64.12 | 0.74× |
| pipeline | tiny | 5 | 3.12 / 5.25 / 8.79 | 2.71 / 4.71 / 6.50 | 0.87× |
| pipeline | reply | 10 | 63.92 / 100.17 / 138.46 | 51.79 / 80.08 / 96.92 | 0.81× |
| pipeline | stream | 95 | 6.38 / 33.75 / 51.79 | 6.21 / 28.67 / 41.12 | 0.97× |
| pipeline | 4k | 5 | 168.58 / 198.08 / 298.79 | 128.21 / 148.04 / 218.75 | 0.76× |
| pipeline | 32k | 5 | 1,351.50 / 1,666.92 / 2,746.21 | 1,020.58 / 1,219.46 / 1,504.79 | 0.76× |
| pipeline | long | 5 | 5,416.92 / 7,001.46 / 10,989.67 | 4,115.29 / 5,101.21 / 6,989.92 | 0.76× |
| pipeline | dense | 3 | 346.00 / 1,431.29 / 1,723.38 | 322.62 / 1,327.75 / 1,853.33 | 0.93× |
| pipeline | boundaries | 16 | 1.79 / 7.92 / 12.58 | 2.50 / 7.92 / 12.21 | 1.40× |
| pipeline | stress | 6 | 54.42 / 201.21 / 231.83 | 55.21 / 139.21 / 151.29 | 1.01× |

### Long inputs by language

Each cell below is a **median in milliseconds** for one 128 KiB synthetic
data file or its corresponding open fence. The pipeline includes both engines.

| Language | Original named | Swift named | Original pipeline | Swift pipeline |
| --- | ---: | ---: | ---: | ---: |
| Swift | 1.594 | 0.967 | 5.241 | 3.974 |
| Rust | 1.560 | 0.933 | 5.221 | 3.956 |
| TypeScript | 1.914 | 1.317 | 5.685 | 4.362 |
| JavaScript | 1.910 | 1.318 | 5.658 | 4.352 |
| Python | 1.587 | 0.928 | 5.217 | 3.931 |

### Selected individual pipeline inputs

A pooled percentile can hide variation across structures and sizes. These
rows isolate single inputs. Units are microseconds, in the same order as above.

| ID | Original µs | Swift µs |
| --- | ---: | ---: |
| md-quotes | 2.58 / 2.75 / 2.83 | 2.96 / 3.42 / 3.54 |
| md-ticks | 4.79 / 7.17 / 7.58 | 10.54 / 11.92 / 19.00 |
| md-unmatched | 77.29 / 85.50 / 123.75 | 137.79 / 151.29 / 169.88 |
| md-references | 198.46 / 239.54 / 345.50 | 57.62 / 67.00 / 124.29 |
| md-dense-128k | 1,370.50 / 1,577.96 / 1,761.71 | 1,271.96 / 1,541.88 / 2,598.92 |
| md-prose-4k | 9.29 / 9.75 / 11.75 | 6.21 / 7.12 / 7.29 |
| md-prose-32k | 67.88 / 71.50 / 89.67 | 44.21 / 52.54 / 58.71 |

### Live memory and packaging

Medians of five fresh processes for the long groups. The [resource probe](../../Footprint/README.md)
retains the public API results. Binary cost is incremental over a common
host and includes the Rust library where applicable. Held bytes measure the
live increase after warmup. They exclude temporary allocation traffic.

| Engine | Binary bytes | Warm bytes | Held bytes | Peak RSS MiB |
| --- | ---: | ---: | ---: | ---: |
| MarkdownBlocks | 92,968 | 0 | 738,592 | 8.75 |
| SwiftMarkdown | 114,040 | 16 | 739,072 | 9.16 |
| RuneHighlights | 1,384,968 | 2,364,096 | 7,307,344 | 19.78 |
| SwiftRune | 1,216,288 | 758,816 | 3,244,112 | 12.61 |

## Reproduce

The machine, toolchains, dialect flags and [measurement methods](../README.md#reproduce)
match the initial run. The clean Release build used a separate scratch
directory from the tests. Five warmup rounds preceded 100 alternating pairs
per input and phase. The guard paused two untimed builds. No timed stage showed a
Playground overlap. Each run has its own original-engine observations. Timing differences
between runs can include unrelated machine load.

Use [3a28026](https://github.com/851-labs/lil-code/commit/3a2802632acbb280f5e18f9ab17e234a6507ccbb)
for the measured candidate with the updated runner. From the
[experiment directory](../../README.md), set the shared activity
marker if required. Then run the following commands.

```sh
scratch=$(mktemp -d)
Scripts/reproduce "$scratch" 100 --swift-only
bin=$(swift build --package-path Bench -c release --scratch-path "$scratch/bench" --show-bin-path)
python3 Specs/noise.py --seed 8514653 --count 25000 | "$bin/CompareMarkdown" --debug
```

To replay the fresh cases against the original build, use the same generator
and the CompareMarkdown executable built at b447c89. The extra parser-only
Rune Markdown versus C probe remains in the original report.

The [raw pairs](pairs.csv.gz) contain 79,800 rows in nanoseconds. The
[summary](summary.csv) includes every group and the non-equivalent raw
stages without ratios. The [resource observations](footprint.csv) cover
60 processes. See also [resource medians](footprint-summary.csv).

```sh
python3 Scripts/summarize.py results/corrected/pairs.csv.gz
python3 Scripts/summarize.py --by-id results/corrected/pairs.csv.gz
python3 Footprint/summarize.py results/corrected/footprint.csv
```
