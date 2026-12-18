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
