#!/bin/sh
# Captures pages as the screen shows them and puts them on one sheet: ./b review [page ...]
# Every page comes in dark, light and both again with the blur that macOS 15 gets instead of glass.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=build/review
if [ $# -eq 0 ]; then set -- $(build/pixelbook --list); fi
mkdir -p "$out"
if [ ! -x build/contact-sheet ] || [ scripts/contact-sheet.swift -nt build/contact-sheet ]; then
    swiftc -O scripts/contact-sheet.swift -o build/contact-sheet &
fi
export LIL_BACKGROUND=1
# Each window quits by itself. The alarm ends one that doesn't.
capture='
name="$1-$2"; rm -f "build/review/$name.png"
case $2 in *fallback) export LIL_GLASS_FALLBACK=1 ;; esac
case $2 in light*) theme=--light ;; *) theme=--dark ;; esac
perl -e "alarm 20; exec @ARGV" build/pixelbook --page "$1" "$theme" --shot "$name" --out build/review'
for page in "$@"; do for look in dark light dark-fallback light-fallback; do echo "$page $look"; done; done |
    xargs -P 6 -L 1 sh -c "$capture" capture
wait
pictures=
for page in "$@"; do for look in dark light dark-fallback light-fallback; do pictures="$pictures $out/$page-$look.png"; done; done
build/contact-sheet "$out/sheet.png" 4 600 $pictures
echo "$root/$out/sheet.png"
missing=0
for picture in $pictures; do [ -s "$picture" ] || { echo "missing: $picture" >&2; missing=1; }; done
if [ -t 1 ]; then open "$out/sheet.png"; fi
exit $missing
