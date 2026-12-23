#!/bin/bash
# The same release toolchain on the development Mac and GitHub's Apple silicon image.
set -euo pipefail
version=27.3
build=27C47
sdk_build=26C57

if [[ $# == 1 && $1 == --select-on-runner ]]; then
    if [[ ${GITHUB_ACTIONS:-} != true || ${RUNNER_ENVIRONMENT:-} != github-hosted ]]; then
        echo "Only switch Xcode on a GitHub-hosted runner." >&2
        exit 1
    fi
    developer="/Applications/Xcode_${version}.app/Contents/Developer"
    if [[ ! -x "$developer/usr/bin/xcodebuild" ]]; then
        echo "This runner lacks Xcode $version ($build). Installed versions:" >&2
        ls -d /Applications/Xcode*.app >&2
        exit 1
    fi
    # Isolated checks run with a clean environment, so DEVELOPER_DIR alone
    # would let them fall back to the runner's default Xcode.
    /usr/bin/sudo -n /usr/bin/xcode-select --switch "$developer"
    export DEVELOPER_DIR="$developer"
    echo "DEVELOPER_DIR=$developer" >> "$GITHUB_ENV"
elif [[ $# != 0 ]]; then
    echo "Usage: bash release/check-xcode.sh [--select-on-runner]" >&2
    exit 2
fi

actual=$(/usr/bin/xcodebuild -version)
sdk=$(/usr/bin/xcrun --sdk macosx --show-sdk-version)
sdk_id=$(/usr/bin/xcrun --sdk macosx --show-sdk-build-version)
echo "macOS $(sw_vers -productVersion) ($(uname -m))"
echo "$actual"
echo "macOS SDK $sdk ($sdk_id)"
swift --version
if [[ $(uname -m) != arm64 || "$actual" != "Xcode $version"$'\n'"Build version $build" ||
      "$sdk" != "$version" || "$sdk_id" != "$sdk_build" ]]; then
    echo "Expected arm64, Xcode $version ($build) and macOS SDK $version ($sdk_build)." >&2
    exit 1
fi
