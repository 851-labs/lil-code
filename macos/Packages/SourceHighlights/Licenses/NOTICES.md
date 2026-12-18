# SourceHighlights origins

The only inputs for native Swift generation are the
[0.7.0 Pierre package](https://registry.npmjs.org/@pierre/highlights/-/highlights-0.7.0.tgz)
and [Unicode 17.0.0 identifier data](https://www.unicode.org/Public/17.0.0/ucd/DerivedCoreProperties.txt).
The generator verifies both SHA-256 hashes and separately verifies the Wasm
payload. It reads individual data files. No npm scripts or JavaScript run.

- Highlights, copyright 2025 Pierre Computer Company,
  [Apache 2.0](Pierre-Apache-2.0.txt). Modified by
  translating the one-shot lexers from the published binary to Swift,
  selecting built-in languages, replacing the record emitter and adapting
  the language and capture tables. No themes or palettes from the package
  are distributed. Its NOTICE.md covers those themes.
- Unicode Character Database, copyright © 1991–2025 Unicode, Inc.,
  [Unicode License v3](Unicode-3.0.txt). The generator
  packs ID_Start and ID_Continue into deduplicated pages.

Keep these notices and both license texts with redistributed code and binaries.
