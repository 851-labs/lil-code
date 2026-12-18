# Direct Swift highlighting from Pierre 0.7.0

**Try [SourceHighlights](../README.md) next** in a separate
Mac integration benchmark. Keep a reusable scanner and use ordered code ranges.
The range index is also independently useful with the current highlighter.
This experiment changes no app code or defaults.

On 45 public files, Swift V2 took **47.25 µs** per call at the
median for complete stored names and UTF-16 ranges. That is
**20.6% less time than V1** and
**42.6% less than Rune Rust**.
V2 had the lowest median on each of the 45 files in both full runs.
Across all 249 standalone snapshots in the first run it beat V1 on
231 and Rust on 243. A [second run](#same-executable-second-run)
after system activity eased showed the same ordering, with lower
absolute times.

## What actually runs

[Pierre writes the lexers in WebAssembly Text](https://pierre.computer/writing/on-highlighting-code).
The published module is the binary form. It can also [run outside a browser](https://webassembly.org/docs/non-web/).
The Pierre archive and [Rune's vendored copy](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights/vendor/README.md)
contain byte-identical `highlights.wasm` files. The runner compares them directly.

- [Rune's native path](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights/src/lib.rs)
  translates the module to Rust ahead of time. The Mac baseline loads its native dylib.
- [Swift V1](../../Rune.md) generates Swift from Rune's translated Rust functions.
  It already uses Swift-specific memory and display handling. SwiftRune is a lab name.
- **Direct Swift V2** decodes Pierre's binary at development time. It resolves
  stacks and branches into Swift locals and control flow. The language rules
  still closely follow Pierre. Native Swift takes over identifier scans,
  token merging, line splitting, UTF-16 conversion and storage. A mutex
  protects each scanner's reusable buffers. There is no runtime interpreter,
  Rust toolchain dependency or fallback in the standalone package.
- **JSC** uses the same Wasm binary through the system JavaScriptCore framework,
  typed buffers and a small local host. There is no browser window. It avoids
  a Swift code generator and has the smallest added payload here. A separate
  development profile sampled Wasm interpreter frames. No entitlement or
  signing changes were made. These results apply only to this process and host.

## Named highlights and display

Each cell gives p50 / p95 / p99 in **microseconds per call**. Lower is faster.
All four paths produce the same ordered UTF-16 ranges and stored names.
For Markdown, every path includes the same MarkdownBlocks parser and
returns the same document and globally positioned highlights. No view
layout, theme application, glyph shaping or drawing is included.

| Work | Inputs | Rune Rust | Swift V1 | Direct Swift V2 | Wasm via JSC |
|---|---:|---:|---:|---:|---:|
| Code · public files | 45 | 82.25 / 520.46 / 837.21 | 59.50 / 367.25 / 601.67 | 47.25 / 305.00 / 461.96 | 1,066.54 / 6,851.50 / 12,247.29 |
| Code · file prefixes | 90 | 37.96 / 328.50 / 602.71 | 28.00 / 223.04 / 431.83 | 20.92 / 176.29 / 361.62 | 416.96 / 3,825.83 / 7,574.21 |
| Code · replies | 5 | 23.08 / 35.96 / 84.92 | 16.62 / 26.12 / 57.58 | 13.58 / 22.58 / 48.42 | 198.21 / 431.00 / 893.42 |
| Code · 128 KiB | 5 | 2,305.58 / 3,773.92 / 5,634.04 | 1,440.25 / 2,437.71 / 4,288.04 | 1,123.62 / 1,933.29 / 4,700.50 | 31,718.29 / 54,039.08 / 84,725.71 |
| Code · tiny | 5 | 7.46 / 12.83 / 31.71 | 6.46 / 11.25 / 14.50 | 5.83 / 10.25 / 23.96 | 42.58 / 85.79 / 273.17 |
| Code · any size | 249 | 22.38 / 531.92 / 2,385.58 | 16.50 / 338.08 / 1,523.58 | 13.12 / 272.67 / 1,226.58 | 251.92 / 6,439.08 / 32,348.88 |
| Markdown · public files, NSString | 45 | 156.92 / 1,082.96 / 1,820.38 | 112.12 / 896.75 / 1,527.71 | 93.58 / 834.38 / 1,509.62 | 1,159.33 / 6,928.29 / 11,793.79 |
| Markdown · public files, Swift ranges | 45 | 137.92 / 768.29 / 1,167.25 | 98.96 / 562.12 / 888.54 | 78.38 / 468.12 / 733.17 | 1,126.62 / 6,864.88 / 11,537.83 |
| Markdown · replies, Swift ranges | 10 | 52.75 / 109.67 / 173.88 | 41.12 / 89.83 / 149.33 | 36.17 / 79.58 / 164.88 | 349.17 / 680.58 / 1,318.58 |
| Markdown · streamed prefixes, Swift ranges | 95 | 6.79 / 33.75 / 75.46 | 6.00 / 25.08 / 55.04 | 5.71 / 23.29 / 51.17 | 23.83 / 284.33 / 537.46 |
| Markdown · 128 KiB, NSString | 5 | 6,355.12 / 11,000.42 / 24,826.92 | 5,209.25 / 8,830.12 / 16,406.71 | 5,066.12 / 8,911.46 / 16,660.04 | 35,272.79 / 59,300.88 / 94,431.75 |
| Markdown · 128 KiB, Swift ranges | 5 | 3,748.54 / 6,602.25 / 10,754.58 | 2,686.21 / 5,127.00 / 13,053.04 | 2,251.04 / 3,663.17 / 6,253.25 | 32,917.21 / 59,589.29 / 85,888.38 |
| Markdown · all, NSString | 197 | 33.88 / 1,574.21 / 6,784.46 | 29.96 / 1,301.62 / 5,494.29 | 29.21 / 1,261.46 / 5,392.67 | 179.54 / 7,741.04 / 37,931.92 |
| Markdown · all, Swift ranges | 197 | 20.00 / 933.08 / 4,002.38 | 16.04 / 685.04 / 2,896.04 | 14.38 / 580.33 / 2,434.54 | 165.75 / 7,430.33 / 35,964.75 |

Holding V2 fixed on the 128 KiB fences, a single forward index of UTF-16
boundaries cut median time from 5,066.12
to 2,251.04 µs.
With Rust fixed the corresponding times were
6,355.12 and 3,748.54 µs.
This separates integration effects from a lexer change. All four use the
same index in the Swift ranges variant. V2 borrows slices and writes
global names directly. The other APIs each take an individual String.
The original NSString path copies each fence with `substring(with:)`.

### Individual languages

The table uses the median **sum** in microseconds for one pass over all
nine files of a language. Source sizes vary across languages. Compare
implementations within each row. Every file was checked before timing.

| Language | UTF-8 bytes | Rune Rust | Swift V1 | Direct Swift V2 | Wasm via JSC |
|---|---:|---:|---:|---:|---:|
| Swift | 59,706 | 946.54 | 627.46 | 482.92 | 10,523.50 |
| Rust | 92,031 | 1,393.09 | 959.71 | 742.67 | 17,015.50 |
| TypeScript | 99,797 | 718.21 | 615.96 | 377.04 | 8,282.33 |
| JavaScript | 111,297 | 2,045.71 | 1,589.71 | 1,309.75 | 29,615.29 |
| Python | 46,615 | 606.37 | 426.71 | 332.75 | 7,456.62 |

### Consistency across engine orders

Each of five consecutive blocks includes all 24 possible engine orders
once per fixture. Within a block, sum the times for a pass over all
45 public files in each round, then take the median of those 24 sums.
The table gives the percentage reduction in this median for V2. A
negative number means V2 took longer. These are repeated measurements
on one machine, with no inference about other devices.

| Work | 1–24 | 25–48 | 49–72 | 73–96 | 97–120 |
|---|---:|---:|---:|---:|---:|
| Stored names vs Rust | 43.1% | 42.9% | 42.8% | 44.2% | 44.3% |
| Stored names vs Swift V1 | 23.0% | 20.9% | 19.8% | 26.4% | 23.3% |
| Markdown with Swift ranges vs Rust | 38.6% | 39.4% | 39.9% | 38.0% | 39.5% |
| Markdown with Swift ranges vs Swift V1 | 19.3% | 20.5% | 19.2% | 18.4% | 20.0% |

### Same executable, second run

Background activity was high during the clean build and the first timing
run. A second full run used the same binary after that activity eased.
Both used the same overlap guard and kept all samples. The first run above
remains the primary one. The table below uses the [repeat samples](repeat-paired.csv.gz)
and [repeat summary](repeat-summary.csv) separately, in microseconds per call.

| Work | Inputs | Rune Rust | Swift V1 | Direct Swift V2 | Wasm via JSC |
|---|---:|---:|---:|---:|---:|
| Code · public files | 45 | 64.08 / 395.50 / 589.29 | 46.54 / 290.17 / 426.71 | 36.75 / 233.29 / 348.54 | 776.46 / 5,071.33 / 7,184.83 |
| Code · file prefixes | 90 | 28.88 / 166.62 / 455.67 | 21.79 / 133.12 / 330.88 | 16.21 / 105.79 / 266.54 | 321.96 / 2,100.12 / 5,669.46 |
| Code · 128 KiB | 5 | 1,776.17 / 2,255.54 / 3,227.50 | 1,034.58 / 1,479.25 / 1,867.42 | 815.62 / 1,232.17 / 1,695.67 | 20,928.46 / 32,217.08 / 41,933.33 |
| Markdown · public files, Swift ranges | 45 | 106.08 / 595.50 / 835.38 | 76.62 / 440.33 / 614.12 | 59.33 / 364.46 / 508.17 | 785.17 / 5,202.12 / 7,574.08 |
| Markdown · replies, Swift ranges | 10 | 42.54 / 73.71 / 99.67 | 33.00 / 57.17 / 79.42 | 29.50 / 55.42 / 76.21 | 280.79 / 418.42 / 648.75 |
| Markdown · 128 KiB, Swift ranges | 5 | 2,977.04 / 3,525.96 / 5,720.71 | 2,049.83 / 2,585.33 / 3,675.04 | 1,691.12 / 2,199.96 / 2,730.71 | 22,067.08 / 34,098.71 / 51,763.38 |

Across the repeat's five blocks of 24 rounds each, the median time to
process all 45 files was 21.5–22.9% lower for V2 than for V1 and
42.5–43.1% lower than for Rust. Absolute times were sensitive to
system activity, especially in the tails. In the first run V2 took
longer at p99 than V1 on the five long standalone code cases and on the
ten replies with Swift ranges, even with a better median.

### Where V2 saves time

These are separate Swift-only interfaces. The raw counter stops at merged
UTF-8 runs. Compact output stores eight bytes per span and looks up its
name on demand. Neither includes stored names. A mismatch in actual names,
ranges or the Swift run count fails the benchmark before timing.

| Work | Swift V1 p50 / p95 / p99, µs | Direct V2 p50 / p95 / p99, µs |
|---|---:|---:|
| Run count · public files | 32.62 / 219.75 / 352.21 | 31.29 / 213.62 / 335.12 |
| Run count · tiny | 2.54 / 6.33 / 8.29 | 2.67 / 5.83 / 17.21 |
| Run count · broader languages | 2.38 / 4.96 / 7.88 | 2.62 / 5.08 / 9.62 |
| Compact · public files | 47.50 / 305.33 / 547.83 | 39.25 / 264.08 / 456.04 |
| Compact · tiny | 4.04 / 7.96 / 10.33 | 4.12 / 7.96 / 10.50 |
| Compact · 128 KiB | 1,181.17 / 2,257.12 / 3,676.58 | 972.21 / 1,688.67 / 3,128.67 |

For a pass over the 45 files the median time changed from
2,295.99 to 2,228.25 µs for raw counts
and from 4,349.09 to 3,371.59 µs for stored names.
The larger saving appeared when the benchmark included display output.
V2 has a slightly higher median on the tiny raw and compact tests
and the broader-language raw counter. Timings of very short inputs
include timer and invocation overhead.

## WasmKit as a direct Swift host

A separate [WasmKit 0.5.1 probe](https://github.com/851-labs/lil-code/tree/942b1745c228694c800605e464b55950b4a88f82/experiments/swift-transcript/V2/Bench/Kit) executes the
same module without JavaScript. Its runtime includes C helpers. The probe
compares each stored name and range against V2. All 135 cases agree.
This comparison covers only the specified public file tags, LF input and
sizes fitting the initial staging buffer. It uses four warmups, then
24 alternating pairs. Compare each row within this separate run.

| Named spans | Inputs | V2 p50 / p95 / p99, µs | WasmKit p50 / p95 / p99, µs |
|---|---:|---:|---:|
| Public files | 45 | 38.33 / 231.17 / 349.21 | 1,448.17 / 7,551.83 / 9,732.33 |
| Prefixes | 90 | 16.83 / 104.25 / 266.71 | 630.75 / 3,212.17 / 7,464.75 |

## Deployment and memory

The fresh-process probes use the same named output. Setup through first
result includes construction and a 937-byte Swift reply after the host has
decoded its fixtures. It excludes process launch. Added size is stripped
probe growth over a control host plus any bundled engine assets. System
frameworks are excluded. Heap figures are median live malloc-zone deltas
after warming and while retaining 226,198 named spans across five 128 KiB files.
Peak RSS includes the process and its input data.

| Engine | Setup + first p50 / p95 / p99, µs | Added bytes | Warm heap, KiB | Extra held heap, MiB | Peak RSS, MiB |
|---|---:|---:|---:|---:|---:|
| Rune Rust | 726.75 / 1,291.17 / 1,930.88 | 1,384,648 | 2,308.5 | 6.97 | 20.91 |
| Swift V1 | 183.79 / 308.79 / 417.54 | 1,216,352 | 741.0 | 6.97 | 19.50 |
| Direct Swift V2 | 140.29 / 252.04 / 318.71 | 1,515,400 | 724.8 | 6.97 | 16.19 |
| Wasm via JSC | 7,562.08 / 12,168.42 / 13,176.12 | 445,866 | 187.5 | 7.89 | 26.98 |

Each row summarizes 24 fresh processes with all orders represented.
The first-call p99 is the maximum of 24 samples. File caches can be warm.
These snapshots do not count allocation traffic. JavaScriptCore can
allocate outside the measured heap. Live bytes and peak RSS differ.

Direct Swift V2 added about 128 KiB more than the Rust path to these
probes. It trades a larger compiled payload and a specialized generator
for fewer runtime dependencies. It generates about 200,000 lines
of ignored Swift from a pinned module. A future Pierre update requires
reviewing the accepted instructions, function roles, memory layout, guards
and language tables, then repeating the parity test. Reusing the system
framework is a simpler build if that maintenance cost dominates.

## Scope and reproduction

- Measured code at [e04a5b8](https://github.com/851-labs/lil-code/tree/e04a5b80b2cec79441115d012a64aaf8da86507d/experiments/swift-transcript/V2).
  The Swift V1 path and the original results are unchanged. The pinned
  macOS baselines are MarkdownBlocks 7279ef5 and RuneHighlights 6328883.
- Apple M4 Max, macOS 27.2.1, Apple Swift 6.4.4, Release. Separate build
  directories for tests and timing. The window measurement guard discards
  overlapping runs. No outlier trimming or subtraction of timer costs.
- [Parity](parity.json) covers 69,938 cases. Of these, 68,063 produced
  highlights and 1,873 were empty. Two oversize inputs were rejected.
  All four main paths agree on 1,427,177 named spans. The standalone
  package also passed 11 Release tests. The comparison exercises all
  186 enabled languages and 65 of 74 possible kinds. Four disabled
  lexers match the pinned reference. See [notices](../NOTICES.md).
- Each complete or unfinished block is scanned from the start. The 1 MiB
  snapshot limit, language guards, recursion and work limits, missing editor
  sessions, plug-ins, themes and HTML restrict equivalence to this task.
  A finite suite cannot guarantee correctness on arbitrary input.
- [Reproduction commands and methodology](../Bench/README.md).
  The 266 original snapshots are supplemented by 45 [public files](manifest.json),
  90 scalar prefixes and 45 open fences. All outputs are checked before eight
  warmups. Over 120 rounds each of 24 four-way permutations runs five times
  per input. Swift-only pairs alternate. The main run contains 136,920 rows
  and 428,160 individual latencies. Percentiles are nearest rank.
- [Paired samples](paired.csv.gz), [group summaries](summary.csv),
  [process samples](resources.csv), [resource summary](resource-summary.csv),
  [separate WasmKit samples](kit.csv.gz) and [WasmKit summary](kit-summary.csv).
