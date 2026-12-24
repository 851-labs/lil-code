#!/bin/sh
# Runs the live package's tests against a real server, each on a new disposable profile.
# Name a current server program: scripts/test-live.sh ../server/target/debug/lil-code
set -eu
program=$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")
[ -x "$program" ] || { echo "no server program at $1" >&2; exit 1; }
"$program" api export | grep -c '"sidebar.read"' >/dev/null || { echo "this server is too old: build ../server first" >&2; exit 1; }
LIL_CODE_BIN="$program" exec "$(dirname "$0")/../b" test live -k "real server"
