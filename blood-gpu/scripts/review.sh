#!/bin/sh
# Captures sections of Miso UI as the screen shows them and puts them on one sheet: ./b review [section ...]
# Every section comes in dark, light, and both again with Reduce Transparency and Increase Contrast.
# One that fails doesn't stop the others. The sheet and the last lines say what is missing.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
out=build/review
known=$(build/miso_ui --list)
if [ $# -eq 0 ]; then set -- $known; fi
for page in "$@"; do
    printf '%s\n' "$known" | grep -qx -- "$page" || { echo "no section is called \"$page\"; there are:" $known >&2; exit 2; }
done
mkdir -p "$out"
# An old sheet must not pass for this one.
rm -f "$out/sheet.png"
if [ ! -x build/contact-sheet ] || [ scripts/contact-sheet.swift -nt build/contact-sheet ]; then
    swiftc -O scripts/contact-sheet.swift -o build/contact-sheet &
fi
export MISO_BACKGROUND=1
# Each window quits by itself. The alarm ends one that doesn't. xargs would stop at a window that was
# killed, so every one counts as a success here; the pictures tell.
capture='
name="$1-$2"; rm -f "build/review/$name.png"
case $2 in *plain) export MISO_LOOK=reduce-transparency,contrast ;; esac
case $2 in light*) theme=--light ;; *) theme=--dark ;; esac
perl -e "alarm 20; exec @ARGV" build/miso_ui --page "$1" "$theme" --shot "$name" --out build/review || echo "$name: the gallery ended with $?" >&2
exit 0'
for page in "$@"; do for look in dark light dark-plain light-plain; do echo "$page $look"; done; done |
    xargs -P 6 -L 1 sh -c "$capture" capture
wait
pictures=
for page in "$@"; do for look in dark light dark-plain light-plain; do pictures="$pictures $out/$page-$look.png"; done; done
build/contact-sheet "$out/sheet.png" 4 600 $pictures
missing=0
for picture in $pictures; do [ -s "$picture" ] || { echo "missing: $picture" >&2; missing=1; }; done
echo "$root/$out/sheet.png"
if [ -t 1 ]; then open "$out/sheet.png"; fi
exit $missing
