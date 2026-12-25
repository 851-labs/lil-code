#!/bin/sh
# Installs the pinned Blood compiler into blood-gpu/.toolchain, away from ~/.blood.
set -eu
version=0.0.23
sha256=f211878a859e2c230a952092a10b07979783afc18d68ab321f4ea927c3e34355
root=$(cd "$(dirname "$0")/.." && pwd)
dir="$root/.toolchain"
if [ -x "$dir/$version/blood" ]; then exit 0; fi
archive=blood-$version-macos-arm64.tar.gz
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if [ -n "${BLOOD_ARCHIVE:-}" ]; then
    cp "$BLOOD_ARCHIVE" "$work/$archive"
else
    curl -fsSL -o "$work/$archive" "https://github.com/anomalyco/blood/releases/download/v$version/$archive"
fi
echo "$sha256  $work/$archive" | shasum -a 256 -c - >/dev/null
mkdir -p "$work/out" "$dir/home"
tar -xzf "$work/$archive" -C "$work/out"
found=$(find "$work/out" -name blood -type f -perm -u+x | head -1)
mv "$(dirname "$found")" "$dir/$version"
echo "Blood $version is ready in $dir/$version"
