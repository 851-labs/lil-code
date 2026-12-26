#!/bin/sh
# Compares what the galleries and Miso Code draw with the approved pictures: ./b pictures [NAME ...] [--approve]
# A name is a section of Miso UI, a story of Pixelbook or a window of Miso Code. Without one, all are
# drawn. --approve keeps the new ones.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
names=
approve=
for argument in "$@"; do
    case "$argument" in
    --approve) approve=--approve ;;
    -*) echo "pictures: no option is called $argument" >&2; exit 2 ;;
    *) names="$names $argument" ;;
    esac
done
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# The names of each app that it knows. Several can know one.
mine() { for name in $names; do "build/$1" --list | cut -f 1 | grep -x -e "$name" || true; done; }
for app in miso_ui pixelbook code; do mine $app >"$work/$app"; done
for name in $names; do
    grep -q -x -e "$name" "$work/miso_ui" "$work/pixelbook" "$work/code" || { echo "pictures: nothing is called \"$name\"" >&2; exit 2; }
done
# No run takes a minute. The alarm ends one that hangs.
draw() {
    if [ -n "$names" ] && [ ! -s "$work/$1" ]; then return 0; fi
    perl -e 'alarm 60; exec @ARGV' "build/$1" --pictures $approve $(cat "$work/$1")
}
draw miso_ui >"$work/miso_ui.out" 2>&1 & first=$!
draw pixelbook >"$work/pixelbook.out" 2>&1 & second=$!
draw code >"$work/code.out" 2>&1 & third=$!
failed=0
wait $first || failed=1
wait $second || failed=1
wait $third || failed=1
cat "$work/miso_ui.out" "$work/pixelbook.out" "$work/code.out"
exit $failed
