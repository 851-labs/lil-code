"""Compile the offline Sparkle probe. Pass --ui to exercise the AppKit prompts."""

import argparse
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
from uuid import uuid4

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import appcast
import bundle
from rehearse import DOWNLOADS, FEED, environment


def fixtures(root, app, sparkle_bin):
    tool = root / "sign_update"
    shutil.copyfile(sparkle_bin / "sign_update", tool)
    bundle.require(bundle.sha256(tool) == appcast.SIGN_UPDATE_SHA256, "Unexpected sign_update tool")
    tool.chmod(0o700)
    seed, public = appcast.test_keys()
    args = SimpleNamespace(public_key=public, feed_url=FEED, download_prefix=DOWNLOADS)
    bundle.validate_url(FEED, rehearsal=True)
    bundle.validate_url(DOWNLOADS, rehearsal=True, prefix=True)
    info = dict(CFBundleName="Lil Code Probe", CFBundlePackageType="APPL",
                CFBundleIdentifier=bundle.BUNDLE_ID, CFBundleExecutable="lil-code",
                CFBundleShortVersionString="0.1.0", CFBundleVersion="1",
                LSMinimumSystemVersion=bundle.MINIMUM, SUDefaultsDomain=f"org.example.probe.{uuid4()}",
                **bundle.update_settings(FEED, public))
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))

    # Only the feed is served. Any attempt to fetch the archive fails the probe.
    archive = root / "fixture.dmg"
    archive.write_bytes(b"Offline feed test. Never installed.")
    update = appcast.Update("0.2.0", 2, 1, bundle.sha256(archive), archive.stat().st_size,
                            appcast.sign(tool, seed.encode(), archive))
    update.verify_image(archive, public)
    xml = update.xml(args)
    cases = {
        "valid": xml,
        "unsigned": xml,
        "invalid": xml,
        "wrong-identifier": xml.replace(bundle.BUNDLE_ID.encode(), b"org.example.other"),
        "insecure-archive": xml.replace(b'enclosure url="https:', b'enclosure url="http:'),
    }
    for mode, content in cases.items():
        feed = app / "Contents/Resources" / f"{mode}.xml"
        feed.write_bytes(content)
        if mode != "unsigned":
            signing_key = appcast.test_keys()[0] if mode == "invalid" else seed
            appcast.sign(tool, signing_key.encode(), feed)
        try:
            actual = appcast.verify_feed(feed.read_bytes(), args)
        except ValueError:
            if mode == "valid":
                raise
        else:
            bundle.require(mode == "valid" and actual == update, f"Unexpectedly accepted {mode} feed")
    return cases.keys()


def compile_host(root, app, sparkle_bin):
    # Compile the package sources in isolation, without fetching dependencies or
    # writing build products into the checkout.
    sources = bundle.ROOT / "macos/Packages/LilCodeUpdates/Sources/LilCodeUpdates"
    framework = sparkle_bin.parent / "Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework"
    destination = app / bundle.FRAMEWORK
    bundle.copy_bundle(framework, destination)
    version = bundle.read_plist(destination / "Resources/Info.plist")["CFBundleShortVersionString"]
    bundle.require(version == bundle.SPARKLE, "Unexpected Sparkle version")
    swiftc = ["/usr/bin/xcrun", "--sdk", "macosx", "swiftc", "-swift-version", "6", "-O",
              "-target", "arm64-apple-macos15.0", "-F", destination.parent]
    subprocess.run([*swiftc, "-parse-as-library", "-emit-module", "-emit-library", "-static",
                    "-module-name", "LilCodeUpdates", "-emit-module-path", root / "LilCodeUpdates.swiftmodule",
                    "-o", root / "libLilCodeUpdates.a", *sorted(sources.glob("*.swift"))], check=True)
    subprocess.run([*swiftc, "-I", root, "-L", root, "-lLilCodeUpdates", "-framework", "Sparkle",
                    "-Xlinker", "-rpath", "-Xlinker", "@executable_path/../Frameworks",
                    "-o", app / bundle.CLIENT, HERE / "main.swift"], check=True)
    subprocess.run(["/usr/bin/codesign", "--sign", "-", app], check=True)
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", app], check=True)
    bundle.inspect_binary(app / bundle.CLIENT, client=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--sparkle-bin", required=True, type=Path)
    parser.add_argument("--ui", action="store_true", help="Run five isolated standard Sparkle UI checks")
    args = parser.parse_args()
    sparkle_bin = args.sparkle_bin.resolve(strict=True)
    original_home = Path.home().resolve()
    with tempfile.TemporaryDirectory(prefix="lil-code-update-probe.", dir="/tmp") as temp:
        root = Path(temp).resolve()
        app = root / "Probe.app"
        for folder in ("Resources", "MacOS", "Frameworks"):
            (app / "Contents" / folder).mkdir(parents=True)
        os.environ.clear()
        os.environ.update(environment(root))
        cases = fixtures(root, app, sparkle_bin)
        compile_host(root, app, sparkle_bin)
        print("Verified the ad hoc host and all five feed fixtures.", flush=True)
        if not args.ui:
            return
        policy = """(version 1)(allow default)
            (deny network-outbound (remote ip "*:*"))
            (deny file-write* (subpath (param "REAL_HOME")))"""
        for mode in cases:
            home = root / mode
            for folder in ("Caches", "Preferences"):
                (home / "Library" / folder).mkdir(parents=True)
            print(f"Checking {mode}", flush=True)
            subprocess.run(["/usr/bin/sandbox-exec", "-D", f"REAL_HOME={original_home}", "-p", policy,
                            app / bundle.CLIENT, mode, "-SUEnableAutomaticChecks", "NO",
                            "-SUFeedURL", "https://override.invalid/appcast.xml",
                            "-AppleLanguages", "(en)", "-AppleLocale", "en_US"],
                           cwd=home, env=environment(home), check=True, timeout=20)
        print("All five AppKit feed checks passed.")


if __name__ == "__main__":
    main()
