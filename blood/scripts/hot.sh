#!/bin/sh
# Runs an app and loads every saved change into it: ./b hot pixelbook
# Expects the compiler in $1 and the app in $2. Stops when the app quits.
set -eu
blood=$1 name=$2
case "$name" in
pixelbook) state=pixelbook.GalleryState ;;
app) state=client.Carried ;;
*) echo "usage: ./b hot app|pixelbook" >&2; exit 2 ;;
esac
folder="$PWD/build/hot"
rm -rf "$folder"
mkdir -p "$folder"
"$blood" build "$name.main" --dev --export-rt -o "build/$name-hot"
"build/$name-hot" --hot "$folder" &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT INT TERM
count=0
touch "$folder/built"
while kill -0 $app 2>/dev/null; do
    if [ -n "$(find . -name '*.blood' -newer "$folder/built" -not -path './.*' -not -path './build/*' | head -1)" ]; then
        touch "$folder/built"
        if "$blood" build "$name.hot_reload" --dev --emit dylib --state-type "$state" -o "$folder/new.dylib"; then
            count=$((count + 1))
            mv "$folder/new.dylib" "$folder/$count.dylib"
        fi
    fi
    sleep 0.1
done
