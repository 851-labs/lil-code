# SourceHighlights

A native Swift source highlighter for macOS 15 and later. A clean checkout
builds offline with Swift 6. The target has no package dependencies. Its
checked-in Swift sources contain the rules from Pierre Highlights 0.7.0
and Unicode 17 identifier data.

```swift
import SourceHighlights

let highlighter = SourceHighlighter()
let code = "let name = \"東京\""
let tag = SourceHighlighter.language(forFilename: "Greeting.swift") ?? ""
let spans = try highlighter.highlight(code, language: tag)
```

Pass a Markdown fence tag directly when available. Each call processes a
complete snapshot, including partial last lines and unfinished strings.
Reuse one scanner per worker. Calls to the same instance serialize and
returned arrays remain valid after the next call. Each eight-byte span
has a UTF-16 `range` in the original string, a capture `name` and a
`role` for a small system palette. Spans exclude CR and LF.

For a whole document, `CodeRegions` validates sorted, nonoverlapping
UTF-16 ranges. `highlight(in:)` borrows the corresponding UTF-8 slices
and returns named spans in document coordinates. A split surrogate pair
is invalid. For a virtualized transcript, highlight only mounted blocks.

There are 186 enabled lexers. Unrecognized and plain text tags produce
no spans. To avoid stalls, the pinned version treats AsciiDoc, Imba,
Marko and reStructuredText as plain text, including in nested fences.
The limit is 1 MiB of UTF-8 per source snapshot. A scan can throw on
size, invalid offsets or exhausted work, storage and nesting limits.
Keep the original text readable and selectable in these cases.

## Verify and update

```sh
swift test -c release
cache=$(mktemp -d)
Scripts/regenerate --check "$cache"
```

The package includes its [generator](Scripts/prepare.py). Regeneration
uses Python 3.9 or later and the standard library. The first run downloads
the pinned Pierre archive and Unicode data. Subsequent runs work offline
with the same cache. The generator verifies both inputs and the embedded
WebAssembly module before translating the lexer instructions to Swift.
Normal builds use the checked-in Swift files directly.

The generator selects Swift integer and SIMD types for the module’s
[memory instructions](https://webassembly.github.io/spec/core/syntax/instructions.html#memory-instructions).
[LinearMemory.swift](Sources/SourceHighlights/LinearMemory.swift) validates
each byte range before access. The lexer supports unaligned words, signed
and unsigned loads, and overlapping copies.

Run `Scripts/regenerate --check "$cache"` to compare all three generated
files without changing them. Use `Scripts/regenerate --update "$cache"` to
replace them. The [decoder](Scripts/Generation/module.py) and
[Swift emitter](Scripts/Generation/emit.py) target the pinned module.
When updating Pierre, review the digests, instruction and memory layout,
disabled languages and license notices. Compare capture names and UTF-16
ranges with the new upstream version and rerun the tests.

Redistribute the [notices and license texts](Licenses/NOTICES.md) with
this package and the apps that link it.
