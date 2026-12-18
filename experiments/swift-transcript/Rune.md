# Native Swift one-shot Rune experiment

This module accepts complete code snapshots and returns ordered, disjoint UTF-16
ranges with Pierre capture names. No external engine is loaded. The generated
Swift functions use structured control flow, fixed-width wrapping operations,
SIMD16, checked loads and stores, and a Swift switch for language dispatch.
The runtime keeps reusable byte storage for the keyword tables, input, scratch
space and Pierre output records. There is no bytecode interpreter.

## Reproduce

From the experiment directory, give Python 3 the same Rune archive used by
the native baseline. A scratch RuneHighlights package containing the archive
after its Scripts/build-native step also works as the argument. To build this
candidate independently of Rust, use the following commands.

```sh
scratch=$(mktemp -d)
rev=ebedb253f7053833a1dc6d0c00513977654bf944
curl -fLsS "https://codeload.github.com/anomalyco/rune/tar.gz/$rev" -o "$scratch/rune.tar.gz"
python3 -B Generation/generate.py "$scratch/rune.tar.gz"
swift test -c release --scratch-path "$scratch/build" --filter SwiftRuneTests
```

The generator checks SHA-256
`6c3fc68688c0019609224b012f4c2a4b4d686fbe286e45d1f84ce7292e4ba0f9`
before reading any archive members. It accepts this revision only. The three
`Sources/SwiftRune/*.generated.swift` files are disposable, ignored build
inputs. Regenerate them before using SwiftPM from a clean checkout.

## Translation and scope

The generator follows the call graph from Rune's one-shot highlight function
(f804) and built-in language dispatch table. It visits 740 reachable
functions and skips the live editing, theming and external plug-in interfaces.
It projects Rune's Unicode 17 ID_Start and ID_Continue properties into packed
pages and copies Pierre's language, token, alias and keyword tables. The four
upstream disabled language IDs are also disabled inside fenced sublanguages.

Use a reusable SwiftHighlighter and call `try lexer.highlight(source, language: tag)`.
The first ASCII whitespace-delimited word selects among 186 active languages.
Unknown, disabled, auto and plain tags return no spans. Inputs above 1 MiB throw
for nonempty tags up to 256 UTF-8 bytes. Each streamed prefix is a fresh snapshot.
The immutable SwiftSpan stores a UTF-16 start and packs a UTF-16 end with
an interned kind in eight bytes. The 1 MiB input cap leaves enough room for
these offsets. Reading `range` or `name` costs a mask or a token table lookup.
The benchmarks also measure conversion to an owned array with a stored
NSRange and String in each record.

Raw `highlightRaw` counts six-byte UTF-8 runs including gaps before line
splitting. Rune's public native bridge does extra work to map these records to
typed UTF-8 ranges and back. Compare final named UTF-16 spans for deployment.

Each instance serializes scans. A single pass over source bytes accounts for
surrogate pairs and omits CR and LF from captures. The Swift runtime retains at
most 2 MiB of scratch pages and imposes a 64 MiB allocation ceiling. Recursive call cycles pass through depth guards.
At most 32 guarded calls may be active at once. Exceeding this or exhausting
Rune's work budget throws SwiftRuneError.exhausted and resets the instance.
The Rust baseline instead reports an empty settled result on budget exhaustion.
This is an experimental translator for this pinned input. Passing differential
tests does not prove parity on every input.

## Provenance and notices

- [Rune](https://github.com/anomalyco/rune/tree/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights)
  and rune-unicode, copyright 2026 Anomaly, [MIT](Generation/Licenses/Rune-MIT.txt).
  Source inputs include generated_highlights.rs.inc, langs.rs and rune-unicode
  tables. Swift runtime and helpers adapt Rune's rt.rs, env.rs and lib.rs.
- [@pierre/highlights 0.7.0](https://www.npmjs.com/package/@pierre/highlights/v/0.7.0),
  copyright 2025 Pierre Computer Company,
  [Apache 2.0](Generation/Licenses/Pierre-Apache-2.0.txt). Rune translated its
  vendored WebAssembly lexers to Rust offline. This experiment further modifies
  that translation into Swift, removes unused interfaces and implements the
  output mapping in Swift.
- Unicode Character Database 17.0.0, copyright © 1991–2025 Unicode, Inc.,
  [Unicode License v3](Generation/Licenses/Unicode-3.0.txt).

Keep these notices and license texts with any redistribution.

### One-shot specialization

The native one-shot path always requests records mode. The experiment keeps
the original rule functions and specializes the common emission and finalization
routines (f81, f82 and f94) for that mode. It reads six-byte runs with UTF-8 end
offsets and a 16-bit token kind directly. One pass maps them to UTF-16 while
splitting CR/LF and joining equal adjacent kinds exposed by zero-width runs.
This replaces f80's intermediate conversion and the bridge's conversion back
to UTF-8. Fuel consumption and buffer growth therefore differ from Rune.
