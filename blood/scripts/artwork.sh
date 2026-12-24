#!/bin/sh
# Compiles the harness marks, shared with the Swift app, into build/Harness.bundle.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
source="$root/../macos/Packages/LilCodeUI/Sources/LilCodeUI/Resources/Harness.xcassets"
out="$root/build/Harness.bundle/Contents/Resources"
if [ -f "$out/Assets.car" ] && [ -z "$(find "$source" -newer "$out/Assets.car" -print | head -1)" ]; then exit 0; fi
mkdir -p "$out"
xcrun actool --compile "$out" --platform macosx --minimum-deployment-target 26.0 "$source" >/dev/null
cat >"$out/../Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.851labs.lilcode.blood.harness</string>
<key>CFBundlePackageType</key><string>BNDL</string>
</dict></plist>
PLIST
