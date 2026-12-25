#!/bin/sh
# Runs the gallery and loads every saved change into its window: ./b hot [flags of the gallery]
# Expects the compiler in $1. Stops when the gallery quits. The page's state survives while its shape does.
set -eu
blood=$1
shift
folder="$PWD/build/hot"
rm -rf "$folder"
mkdir -p "$folder"
# Before the build, so that a change saved during it is loaded too.
touch "$folder/built"
"$blood" build pixelbook.main --dev --export-rt -o build/pixelbook-hot
build/pixelbook-hot --hot "$folder" "$@" &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT INT TERM
count=0
while kill -0 $app 2>/dev/null; do
    if [ -n "$(find apps pkg -name '*.blood' -newer "$folder/built" | head -1)" ]; then
        touch "$folder/built"
        if "$blood" build pixelbook.hot_reload --dev --emit dylib --state-type pixelbook.State -o "$folder/new.dylib"; then
            count=$((count + 1))
            mv "$folder/new.dylib" "$folder/$count.dylib"
        fi
    fi
    sleep 0.1
done
