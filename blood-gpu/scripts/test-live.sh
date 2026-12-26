#!/bin/sh
# Runs the tests that need a server, each on a new disposable profile. Without it they pass without running.
# Name a current server program: scripts/test-live.sh ../server/target/debug/miso
set -eu
[ $# -eq 1 ] || { echo "usage: scripts/test-live.sh SERVER_PROGRAM" >&2; exit 1; }
program=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
[ -x "$program" ] || { echo "no server program at $1" >&2; exit 1; }
"$program" api export | grep -c '"workspace.read"' >/dev/null || { echo "this server is too old: build ../server first" >&2; exit 1; }
MISO_BIN="$program" exec "$(dirname "$0")/../b" test pkg/connection pkg/desk features -k "real server"
