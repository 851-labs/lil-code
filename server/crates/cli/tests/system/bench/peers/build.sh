#!/bin/sh
# Build outside the workspace. Reuse serde_json from the server's locked, cached crates.
set -eu
[ "$#" = 1 ] || { echo "Usage: $0 OUTPUT" >&2; exit 2; }
umask 077
here=$(CDPATH='' cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/lil-code-peer.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/src"
cp "$here"/*.rs "$tmp/src/"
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
