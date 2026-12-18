# Native event parsing

This separate probe compares the C parser in MarkdownBlocks with Rune’s own
Rust Markdown parser. It performs no Swift document construction, UTF-16
mapping, highlighting or layout. Neither Swift candidate links these probes.

Run after the [lab setup](../README.md) has prepared the Rune archive and
`specs.jsonl`. Use the same activity marker as for the other timed runs.

```sh
Scripts/isolated.py python3 ParserProbe/run.py "$scratch" --rounds 100 > "$scratch/native.csv"
python3 ParserProbe/summarize.py "$scratch/native.csv" > "$scratch/native-summary.csv"
```

The runner checks the archive, C sources, spec file and final framed inputs
against SHA-256 pins. It builds offline in a temporary directory, using
`swiftc -O` only to export the 152 Markdown [snapshots](../Corpus.md). The same
native executable also processes the 652 CommonMark and 677 GFM
[examples](../Specs/README.md). The two specs overlap.

## What each engine does

- [MD4C](../../../macos/Packages/MarkdownBlocks) as pinned in 7279ef5 builds
  with Clang `-O3` using the package flags. It recognizes tables, task lists,
  strikethrough and permissive URL, WWW and email autolinks. Block and inline
  HTML recognition are disabled. All block, span and text callbacks go to a
  native C sink.
- [rune-markdown](https://github.com/anomalyco/rune/tree/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-markdown)
  builds unmodified with `rustc -O`, edition 2024. `Parser::new_ext` enables
  tables, task lists, strikethrough and bare URL autolinks. The parser also
  recognizes HTML, has different bare-link rules and imposes a default nesting
  limit of 128. It constructs an event vector with source byte ranges. The
  Rust sink visits the entire iterator, including inline events, and drops it.
  This is the crate API with the closest extension set selected for the lab.
  Application-specific processing is outside the comparison.

After five complete warmup passes each sample records one invocation per
engine, alternating which runs first by input and round. The Rust driver uses
`Instant` around the call, including the C ABI boundary for MD4C. Both native
sinks count events, inline openings (including inline code) and text bytes
(excluding break events), checked after every call against the preflight
counts. Event counts naturally differ with callback granularity. Formatting,
audit hashing, fixture I/O and compilation are outside the timed intervals.
The summary pools invocations per group, using nearest-rank p50, p95 and p99
in nanoseconds. Tiny examples are sensitive to timer resolution and call
overhead. The raw CSV can also be read as `.csv.gz`.

## Interpreting the audit

An untimed 64-bit rolling fingerprint folds text bytes, breaks, structural
and inline tags, heading levels, ordered starts, task state, fence info and
link/image destinations and titles. It ignores text chunk boundaries,
MD4C’s document and table-section wrappers, table alignment and header flags,
list delimiters, source offsets and reference metadata. Inline code and table
rows are mapped to common tags. Entities and escapes retain the form delivered
by each engine. For example, MD4C can deliver literal `&amp;` in an attribute
where Rune returns `&`.

`matched` means agreement on this partial projection only. The audit cannot
establish conformance or display parity. `rune_plus_lf` marks mismatches with
one extra MD4C payload byte where appending LF to Rune’s input in a separate
untimed diagnostic makes the fingerprints match. MD4C adds a final newline
to unterminated code lines. Both measured inputs always stay identical.
`different` covers all other mismatches. Where only some inputs match, a
second summary row gives timings for that subset. Avoid cross-engine speed
claims on mismatched output or comparisons with Swift display-ready timings.

Keep the [MD4C MIT notice](../../../macos/Packages/MarkdownBlocks/Sources/CMD4C/LICENSE.md)
and the [Rune MIT notice](../Generation/Licenses/Rune-MIT.txt) with any
redistribution of those sources or binaries. The lab stores neither here.
