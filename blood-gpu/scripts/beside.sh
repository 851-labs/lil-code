#!/bin/sh
# Puts pictures of ./b pixelbook --review next to the Swift ones: scripts/beside.sh SWIFT_FOLDER NAME ...
# Ours is on the left. The sheet is build/beside.png, and names are those of the files, without .png.
set -eu
swift=$1
shift
cd "$(dirname "$0")/.."
if [ ! -x build/contact-sheet ] || [ scripts/contact-sheet.swift -nt build/contact-sheet ]; then
    swiftc -O scripts/contact-sheet.swift -o build/contact-sheet
fi
pictures=
for name in "$@"; do pictures="$pictures build/pixelbook-review/$name.png $swift/$name.png"; done
build/contact-sheet build/beside.png 2 1420 $pictures
echo "$PWD/build/beside.png"
