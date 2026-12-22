#!/bin/sh
# Build outside the workspace. Reuse serde_json from the server's locked, cached crates.
set -eu
case "$#" in
    1) ;;
    2) [ "$(uname -s)" = Linux ] && [ "$1" != "$2" ] ||
        { echo "Use distinct peer and replay outputs on Linux" >&2; exit 2; } ;;
    *) echo "Usage: $0 PEER [LINUX_REPLAY_DRIVER]" >&2; exit 2 ;;
esac
umask 077
here=$(CDPATH='' cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/lil-code-peer.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/src"
cp "$here"/*.rs "$tmp/src/"
if [ "$#" = 2 ]; then
    mkdir "$tmp/src/bin"
    mv "$tmp/src/native.rs" "$tmp/src/bin/replay.rs"
fi
cp "$here/../../../../../../Cargo.lock" "$tmp/"
cat > "$tmp/Cargo.toml" <<'TOML'
[workspace]
[package]
name = "bench-peer"
version = "0.0.0"
edition = "2024"
publish = false
[dependencies]
serde_json = "1"
TOML
cargo build --offline --release --quiet --manifest-path "$tmp/Cargo.toml" --target-dir "$tmp/target"
install -m 700 "$tmp/target/release/bench-peer" "$1"
if [ "$#" = 2 ]; then
    install -m 700 "$tmp/target/release/replay" "$2"
fi
