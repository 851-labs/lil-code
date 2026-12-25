#!/bin/sh
# Captures a running window as the screen shows it, native panes included: scripts/shot.sh PID OUT.png
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$root/build"
if [ ! -x "$root/build/window-id" ] || [ "$root/scripts/window-id.swift" -nt "$root/build/window-id" ]; then
    swiftc -O "$root/scripts/window-id.swift" -o "$root/build/window-id"
fi
window=$("$root/build/window-id" "$1")
# macOS updates a covered window only when somebody looks at it: the first capture gets the frame before.
screencapture -x -o -l "$window" "$2"
screencapture -x -o -l "$window" "$2"
