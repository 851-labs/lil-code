# Isolated footprint probes

Run from `experiments/swift-transcript` after building the Release `Measure` target.
Use the same fresh scratch build and trusted reference library as the timing run.
Set `bin` to the path printed by SwiftPM's `--show-bin-path` for that build and
`lib` to the absolute path of its `libRuneHighlights.dylib`.

```sh
python3 Scripts/isolated.py python3 Footprint/run.py "$bin" "$lib" > "$scratch/footprint.csv"
```

The default run covers the entire `reply`, `32k` and `long` groups in both
families. Use `--ids FILE` to restrict the groups to previously verified IDs
(one per line), `--family markdown` or `--family rune` for one pair, and
`--groups reply long` for a subset of groups. Check complete outputs with the
bench comparators before interpreting differences. The `units` column only
counts blocks plus inlines or named spans.

Each group gets five pairs of fresh processes by default, alternating launch
order. A separate exporter builds the inputs once from `Corpus`. The driver
sends identical UTF-8 JSON to the two probes in each pair. Each probe decodes
the group, creates one lexer if applicable, then processes the entire group
twice. It retains a full batch of outputs until each pass ends. No other
engine is linked into the probe.

## Reading the CSV

- `before` follows input decoding, `ready` follows engine initialization,
  `warm` follows release of the first batch, `held` retains the second batch
  and `released` follows release of that batch. Inputs and lexer stay live
  through the final snapshot.
- `blocks` and `bytes` come from `malloc_zone_statistics(nil, ...)` across all
  allocator zones. Subtract `before` from `warm` to estimate retained engine
  and runtime state. Subtract `warm` from `held` to estimate live display
  output, including the outer array. These are net differences in live heap
  storage. Temporary allocations, allocation traffic and untracked virtual
  memory can escape these counts.
- `released_peak_rss_bytes` is the process high-water mark through the last
  snapshot from macOS `getrusage(RUSAGE_SELF)`. It includes startup, input
  decoding, code pages, scratch buffers and both passes. A high initial peak
  can mask later growth.
- Add `probe_bytes` and `dylib_bytes`, then subtract `host_bytes` for a rough
  incremental file size over a shared host that passes strings through.
  Executables link the specific Release objects using `swiftc -O` for macOS
  15 with `-dead_strip -S -x` to remove dead code, debug information and
  local symbols. Only the Rust probe needs the separate Release dylib.
  Differences include wrappers, linker padding and code signatures. Actual
  app size depends on its own linking choices.

Use `python3 Footprint/summarize.py "$scratch/footprint.csv"` to check paired
input sizes and output counts, and print group medians. Negative net deltas
are possible if process-wide storage is released between snapshots.
