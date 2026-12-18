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
no spans. AsciiDoc, Imba, Marko and reStructuredText stay disabled even
inside other lexers because of [upstream hangs](Licenses/NOTICES.md).
The limit is 1 MiB of UTF-8 per source snapshot. A scan can throw on
size, invalid offsets or exhausted work, storage and nesting limits.
Keep the original text readable and selectable in these cases.

## Verify and update

```sh
swift test -c release
cache=$(mktemp -d)
Scripts/regenerate --check "$cache"
```

Only regeneration requires the full repository, Python 3.9+ and either a
previous input cache or network access. The [generator](../../../experiments/swift-transcript/V2/Generation/README.md)
checks the upstream digests and translates Pierre's binary instructions
to Swift during development. The app needs no Rust toolchain, dynamic
lexer library, JavaScript or WebAssembly runtime.

Use `Scripts/regenerate --update "$cache"` to replace the three generated
Swift files. The script adjusts the relative license references. Review
changes to the pinned inputs and notices, run the tests and repeat the
[reference comparison](../../../experiments/swift-transcript/V2/Bench/README.md)
when changing language behavior. The [lab measurements](../../../experiments/swift-transcript/V2/results/README.md)
cover scanning and display ranges. They exclude layout and drawing.

Redistribute the [notices and license texts](Licenses/NOTICES.md) with
this package and the apps that link it.
