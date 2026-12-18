# Generate Swift from the published Pierre package

From the experiment directory, use a new or previously verified scratch
directory. The first run downloads the package and Unicode data.

```sh
scratch=$(mktemp -d)
python3 -B V2/prepare.py "$scratch"
swiftc -parse V2/Sources/SourceHighlights/*.generated.swift
```

The decoder accepts one exact module. The emitter follows calls from
the 186 enabled built-in language entries, the plain entry and the state
reset routine. Swift implements the host operations, dispatch guards,
common identifier scan, lookahead and token emission. Generation uses
Python 3.9 or later and its standard library. The generated files are
ignored. See [origins and notices](../NOTICES.md).
