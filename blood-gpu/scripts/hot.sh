#!/bin/sh
# Runs a gallery and loads every saved change into its window: ./b hot [playground] [flags of the gallery]
# Expects the compiler in $1 and the app in $2. Stops when the gallery quits. The page's state survives
# while its shape does.
set -eu
blood=$1
app=$2
shift 2
folder="$PWD/build/hot-$app"
mkdir -p "$folder"
rm -f "$folder"/*.dylib
# Before the build, so that a change saved during it is loaded too.
touch "$folder/built"
"$blood" build "$app.main" --dev --export-rt -o "build/$app-hot"
"build/$app-hot" --hot "$folder" "$@" &
running=$!
trap 'kill $running 2>/dev/null || true' EXIT INT TERM
count=0
while kill -0 $running 2>/dev/null; do
    if [ -n "$(find apps pkg -name '*.blood' -newer "$folder/built" | head -1)" ]; then
        touch "$folder/built"
        if "$blood" build "$app.hot_reload" --dev --emit dylib --state-type "$app.State" -o "$folder/new.dylib"; then
            count=$((count + 1))
            mv "$folder/new.dylib" "$folder/$count.dylib"
        fi
    fi
    sleep 0.1
done
