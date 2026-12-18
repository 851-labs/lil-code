# Separate browser-free and JavaScript-free Wasm probe

[WasmKit 0.5.1](https://github.com/swiftwasm/WasmKit/tree/b6272c1b4ce19c32adefa6ea2a487665d7d1d000)
executes the original Pierre Wasm instructions locally. The native V2
candidate does not depend on WasmKit. This probe downloads a checksum-pinned
source archive into scratch, keeps its MIT license, and compiles only the
interpreter, parser, types and the runtime's own C helpers. The minimal
manifest enables the default FileSystem, MultiThread and Disassembler flags
and RawLayout for the engine. It avoids pulling in unrelated CLI and code
generator dependencies. No WasmKit implementation is copied into this repo.

Run after the [main comparison](../README.md), using Swift 6.3 or later.

```sh
V2/Bench/Kit/reproduce "$scratch"
```

The executable loads the verified module once. Swift implements both
Unicode callbacks, leaves plug-in callbacks empty and disables the same
six aliases in memory. The original module writes UTF-16 records in mode 3.
The adapter only accepts the exact file tags from the manifest, no CR and
inputs that fit the initial guest staging space. This covers all 45 files
and their 90 prefixes. These files are 35 to 37,211 bytes before truncation.
There is no claim about larger inputs, aliases, sessions or other fixtures.

Each case must exactly match native V2's complete stored names and ranges
before four warmups and 24 alternating paired rounds. The summary checks
input identities, sizes and result counts against the main run. Compare
WasmKit with the V2 samples from this **separate** run. No browser window,
JavaScriptCore, Rust package, user data or live traffic is involved.
