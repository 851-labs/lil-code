# SourceHighlights

An experimental Swift highlighter for complete code snapshots. It uses
[Pierre Highlights](https://pierre.computer/writing/on-highlighting-code)
directly. The standalone target has no package dependencies and uses no
WebAssembly or JavaScript engine at runtime.

See the [Release comparison](results/README.md) and
[reproduction instructions](Bench/README.md) for the two native Swift
implementations, the Rust package and the direct Wasm hosts.

## Where Swift enters the pipeline

Pierre writes in [WebAssembly Text](https://pierre.computer/writing/on-highlighting-code).
Its published module contains the binary instructions.
[Native Rune](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights/src/lib.rs)
translates them to Rust ahead of time.
[Swift V1](../Rune.md) uses that generated Rust as a development input.

V2 reads the binary itself. It converts the reachable rule functions
to Swift at generation time, retaining their control flow. Swift-specific
code handles identifier scanning, Unicode tables, checked memory access,
aligned token storage and conversion to UTF-16. No Swift port in this lab
includes the entire Rune UI toolkit. The two [runtime probes](Bench/README.md)
are separate benchmark executables.

## Build on macOS 15 or later

From the experiment directory, use Xcode with Swift 6 and Python 3.9+.

```sh
scratch=$(mktemp -d)
python3 -B V2/prepare.py "$scratch"
swift test -c release --package-path V2 --scratch-path "$scratch/test"
swift build -c release --package-path V2 --scratch-path "$scratch/build"
```

Generation reads three files from the verified Pierre archive and the
identifier properties from Unicode. It creates ignored Swift sources.
See [generation](Generation/README.md) and [notices](NOTICES.md).

## Display output

```swift
import SourceHighlights

let lexer = SourceHighlighter()
let code = "let city = \"東京\""
let compact = try lexer.highlight(code, language: "swift")
var stored = [NamedHighlight]()
try lexer.appendNamed(code, language: "swift", offset: 7, to: &stored)
```

The compact array stores eight bytes per span with a name lookup by kind.
The second API appends stored names and UTF-16 ranges in the containing
document's coordinates. Both exclude carriage returns and line feeds.
The returned values remain valid after subsequent calls. A mutex protects
one reusable scanner. Separate instances can scan independently.

A Markdown parser can also supply ordered, nonoverlapping UTF-16 ranges
in its display string. The scanner borrows the corresponding UTF-8
slices and returns names in document coordinates. Endpoints may separate
combining scalars. A range splitting a surrogate pair throws.

```swift
import Foundation

let title = "Example 🌏\n"
let display = title + code
let range = NSRange(location: title.utf16.count, length: code.utf16.count)
let fences = try CodeRegions(display, regions: [.init(range: range, language: "swift")])
let highlights = try lexer.highlight(in: fences)
```

Each call reparses the supplied snapshot. The one-shot lexer omits themes,
HTML, editor sessions and plug-ins. Plain, disabled and unsupported languages
return no spans. For nonempty tags of at most 256 UTF-8 bytes the input
limit is 1 MiB. Errors include exhaustion of the work, recursion or storage
limits. There is no fallback to another engine. This package is separate
from the app and does not change its highlighter.
