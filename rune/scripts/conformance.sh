#!/bin/sh
# Prove that the window itself exercises the whole API against a real server.
# Build it first: cargo build -p lil-code in ../server.
set -eu
cd "$(dirname "$0")/.."
ledger=$(mktemp)
trap 'rm -f "$ledger"' EXIT
LIL_RUNE_LEDGER="$ledger" cargo test -p lil-code-rune --lib
LIL_RUNE_LEDGER_READ="$ledger" cargo test -p lil-code-rune --lib -- \
    --ignored --exact conformance::the_app_exercised_every_method --nocapture
