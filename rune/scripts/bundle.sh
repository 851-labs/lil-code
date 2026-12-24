#!/bin/sh
# Build "Lil Code Rune.app" with its own copy of the server beside it.
# Usage: scripts/bundle.sh [release|debug]. Signed ad hoc, for local use.
set -eu
cd "$(dirname "$0")/.."
profile=${1:-release}
case $profile in
    debug) flag= ;;
    release) flag=--release ;;
    *) echo "Use debug or release" >&2; exit 2 ;;
esac
cargo build --locked $flag -p lil-code-rune
(cd ../server && cargo build --locked $flag -p lil-code)

app="target/$profile/Lil Code Rune.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "target/$profile/lil-code-rune" "$app/Contents/MacOS/"
cp "../server/target/$profile/lil-code" "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleIdentifier</key><string>com.851labs.lil-code.rune</string>
    <key>CFBundleName</key><string>Lil Code Rune</string>
    <key>CFBundleExecutable</key><string>lil-code-rune</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>0.1.0</string>
    <key>LSMinimumSystemVersion</key><string>13.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign - "$app/Contents/MacOS/lil-code"
codesign --force --sign - "$app"
echo "$app"
