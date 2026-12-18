# RuneHighlights

This Swift 6 package for macOS 15 and later returns named [Pierre](https://www.npmjs.com/package/@pierre/highlights/v/0.7.0) captures for a fenced code string. It uses [Rune’s native translation](https://github.com/anomalyco/rune/tree/ebedb253f7053833a1dc6d0c00513977654bf944/crates/rune-highlights) of the lexers. The app does no fetching or source compilation.

## Use from Swift

Create one highlighter on a serial background queue and reuse it. Feed the source exactly as it will be displayed. The returned ranges are sorted, disjoint UTF-16 ranges for that revision, suitable for an attributed string. Match a capture such as `keyword.declaration` directly or use its parent `keyword` in the theme. The lexer may include trailing spaces in a capture and may leave gaps.

```swift
import RuneHighlights

let lexer = try RuneHighlighter()
let spans = try lexer.highlight("let greeting = \"Hello, 🌊\"", language: "swift")
for token in spans {
    print(token.range, token.name)
}
```

The first word of the fence tag chooses a language or alias. Unknown, disabled and plain languages yield an empty array. Inputs over 1 MiB throw `RuneError.sourceTooLarge`. A missing native library throws `RuneError.libraryUnavailable`. The host can keep the code readable as plain text in either case. The benchmark should propagate errors to avoid silently timing a fallback.

## Build and test

Run `swift test` from this package for the pure Swift boundary tests. This needs neither Rust nor a prebuilt library.

To enable the real lexer, use Xcode and a recent stable Rust toolchain with Cargo. The first build downloads a checksum-pinned source archive and the locked libc dependency. Only three native crate source directories are extracted. The script keeps sources, Rust artifacts and the finished library in `.build/native/`.

```sh
Scripts/build-native
RUNE_NATIVE_TESTS=1 RUNE_BENCHMARK=1 swift test -c release --no-parallel
cargo test --release --locked --offline --manifest-path Native/Cargo.toml --target-dir .build/native/test
```

For a command-line benchmark, pass the trusted absolute file URL of `.build/native/libRuneHighlights.dylib` to `RuneHighlighter(libraryURL:)`. The default initializer looks only in the app’s `Contents/Frameworks`. Package the library there and copy the entire `Licenses/` directory to `Contents/Resources/RuneHighlights/`. Sign the native library before signing the enclosing app. Do not commit generated binaries.
