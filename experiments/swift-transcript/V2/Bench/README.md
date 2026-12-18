# Compare three native paths and a direct Wasm host

The standalone Swift package does not import this benchmark. The comparator
uses the original RuneHighlights and MarkdownBlocks packages unchanged, the
first Swift experiment, SourceHighlights and a separate JavaScriptCore host.

The host loads the same verified Pierre module. Swift passes UTF-8 bytes in
a typed array, calls the module once per block and reads UTF-16 line records
from linear memory. It supplies Unicode identifier tests and empty plug-in
callbacks, disables the same six aliases, and splits bare CR where needed.
It uses the system JavaScriptCore framework and no browser window. This
measures that particular host under the current process permissions.

The `check` command uses the same probes as the original highlighting test.
The timed command also compares every returned name and UTF-16 range on
all timed inputs, before any warmup. It fails on any difference. Compare
the first two Swift-only measurements separately from stored names.

| Phase | Work |
|---|---|
| runs | Count merged UTF-8 runs before display conversion, Swift only |
| compact | Return 8-byte spans with UTF-16 positions and a kind, Swift only |
| named | Return 32-byte spans with stored UTF-16 ranges and names |
| display | Parse Markdown, use NSString substrings for fences and return the document with globally placed named spans |
| regions | Same output using a shared Swift index of code regions. The direct Swift path borrows the slices. The other APIs require individual strings. |

Eight warmups precede recording. A round visits a fixed list of inputs.
On each input all four orders of first position occur equally often over
24 rounds, with all 24 permutations represented. Swift-only pairs alternate.
The timer includes the full call, reading the count and releasing the result.
Serialization runs after timing. No I/O, source generation, parsing of the
manifest, comparison with an oracle, theme lookup or UI rendering is timed.

`inputs.py` reads a fixed public Git revision and the verified npm archive.
It uses nine files in each of five languages. Swift, Rust, TypeScript and
Python files span the sorted size range. Nine JavaScript files come from
the Pierre distribution. The comparator verifies every source hash and
adds 25% and 80% Unicode scalar prefixes and an unfinished Markdown fence
for each file. These supplement all 266 original snapshots. Prefix calls
are independent full parses. No personal chat data is used.

## Reproduce

From the experiment directory on Apple silicon with Swift 6, Python 3.9+,
Cargo, access to the pinned public Git history, npm and Unicode archives
and the original Mac package revisions, run the following.

```sh
scratch=$(mktemp -d)
V2/Bench/reproduce "$scratch" 120
```

The comparison requires Rust to build the reference. The [direct Swift
target](../README.md) builds separately without Rust. When coordinating
with a frame benchmark, set `TRANSCRIPT_WINDOW_MARKER` to its marker path.
The script defers while fresh, pauses SwiftPM builds and discards and
repeats any overlapping timing run.

The summary contains nearest-rank percentiles of pooled individual calls
and of the per-round sums across a group. The latter gives more weight to
expensive inputs. Wins compare each input's median for V2 with the other
engine's median. To regenerate just the table from published data, use

```sh
python3 -B V2/Bench/summarize.py V2/results/paired.csv.gz "$scratch"
```

The separate resource probe links one engine at a time with the Release
objects. It rotates through all orders in 24 groups of four fresh processes.
Setup includes construction and the first named Swift reply after decoding
fixtures. It excludes process launch and may benefit from OS file caches.
After warming all five long code samples, it holds their named arrays at
once, then releases them. Heap counts measure live blocks and bytes from
malloc zones at snapshots. Peak resident size covers the process so far.
These are neither cumulative allocations nor physical memory attributable
solely to one engine. The byte estimate subtracts a no-engine host from
the stripped probe and adds the Rust dylib or Wasm and catalog assets.
System frameworks are excluded.

## Repeat on the same executable

The published data includes a second full timing run with the process
restarted. It uses the same executable and the same verified inputs.
From the experiment directory with the original scratch path still set,
use a second output directory. A marker overlap returns 75 and produces
no timed output. Rerun the affected command in that case.

```sh
mkdir "$scratch/repeat"
bin=$(swift build --package-path V2/Bench -c release --scratch-path "$scratch/bench" --show-bin-path)
lib="$scratch/reference/RuneHighlights/.build/native/libRuneHighlights.dylib"
Scripts/isolated.py "$bin/Compare" "$lib" "$scratch/pierre" 120 > "$scratch/repeat/paired.csv"
gzip -n -9 -c "$scratch/repeat/paired.csv" > "$scratch/repeat/paired.csv.gz"
python3 -B V2/Bench/summarize.py "$scratch/repeat/paired.csv.gz" "$scratch/repeat"
```

For the independent WasmKit comparison without JavaScript, see the
[optional runtime probe](Kit/README.md).
