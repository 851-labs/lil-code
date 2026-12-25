#!/bin/sh
# Installs the pinned Blood compiler into blood-gpu/.toolchain, away from ~/.blood.
set -eu
version=0.0.22
sha256=c25990eff1787df0a1be04a66173f5f46c32d0c9c90766ec3b28a70d6f17d5c4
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
