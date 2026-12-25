#!/bin/sh
# Rebuilds pkg/mac/gen from the installed macOS SDK. Add classes to bindings/classes.txt first.
set -eu
here=$(cd "$(dirname "$0")/bindings" && pwd)
work="$here/../../build/bindings"
mkdir -p "$work"
if [ ! -f "$work/digest.json" ] || [ "$here/digest.py" -nt "$work/digest.json" ] || [ "$here/headers.m" -nt "$work/digest.json" ]; then
    xcrun clang -x objective-c -fobjc-arc -isysroot "$(xcrun --show-sdk-path)" -target arm64-apple-macos26.1 \
        -fsyntax-only -Xclang -ast-dump=json "$here/headers.m" >"$work/ast.json"
    python3 "$here/digest.py" "$work/ast.json" "$work/digest.json"
    rm "$work/ast.json"
fi
python3 "$here/generate.py" "$work/digest.json" "$here/../../pkg/mac/gen" "$here/classes.txt" "$here/hand.txt" "$here/super.txt" "$here/overrides.txt"
