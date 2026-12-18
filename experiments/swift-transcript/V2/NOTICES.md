# SourceHighlights origins

The only inputs for native Swift generation are the
[0.7.0 Pierre package](https://registry.npmjs.org/@pierre/highlights/-/highlights-0.7.0.tgz)
and [Unicode 17.0.0 identifier data](https://www.unicode.org/Public/17.0.0/ucd/DerivedCoreProperties.txt).
The generator verifies both SHA-256 hashes and separately verifies the Wasm
payload. It reads individual data files. No npm scripts or JavaScript run.

- Highlights, copyright 2025 Pierre Computer Company,
  [Apache 2.0](../Generation/Licenses/Pierre-Apache-2.0.txt). Modified by
  translating the one-shot lexers from the published binary to Swift,
  selecting built-in languages, replacing the record emitter and adapting
  the language and capture tables. No themes or palettes from the package
  are distributed. Its NOTICE.md covers those themes. The benchmark-only
  JavaScriptCore host adapts the package's highlighter.js for typed buffer
  access from Swift and for the same disabled languages as the reference.
- Unicode Character Database, copyright © 1991–2025 Unicode, Inc.,
  [Unicode License v3](../Generation/Licenses/Unicode-3.0.txt). The generator
  packs ID_Start and ID_Continue into deduplicated pages.
- The earlier Swift experiment and Rune informed the checked accessors,
  guard design, interface and compatibility choices. Rune, copyright
  2026 Anomaly, [MIT](../Generation/Licenses/Rune-MIT.txt).
  The [pinned native reference](https://github.com/anomalyco/rune/blob/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights/src/lib.rs#L94-L97)
  disables four lexers that can hang. This experiment does the same,
  including in nested fences. No Rune code generator, source archive,
  Rust toolchain or crate is needed to build the standalone candidate.

The optional [WasmKit probe](Bench/Kit/README.md) fetches WasmKit 0.5.1
into scratch only. Its [MIT license](https://github.com/swiftwasm/WasmKit/blob/b6272c1b4ce19c32adefa6ea2a487665d7d1d000/LICENSE),
copyright 2020 Akio Yasui, remains with those sources. No WasmKit code or
compiled binary is distributed in this repository.

Keep these notices and the three license texts with redistributed code
and binaries.
