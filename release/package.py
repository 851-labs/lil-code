"""Create a versioned ad hoc Lil Code.app from one immutable source snapshot."""

import argparse
import json
import subprocess
import tempfile
from pathlib import Path

import bundle
import helper
import review
from bundle import require


def verify_pin(macos: Path) -> None:
    lock = json.loads((macos / "Package.resolved").read_bytes())
    pins = [pin for pin in lock["pins"] if pin["identity"] == "sparkle"]
    require(len(pins) == 1 and pins[0]["location"] == "https://github.com/sparkle-project/Sparkle.git"
            and pins[0]["state"] == {
                "version": bundle.SPARKLE,
                "revision": "bef2743ccad93e1c04e70c44cd80252d90d2637f",
            }, "Expected the official Sparkle 2.11.0 pin")


def package(revision: str, version: str, build: str, previous_build: str, output: Path,
            feed_url=None, public_ed_key=None) -> None:
    output = bundle.check_output(output)
    bundle.validate_version(revision, version, build, previous_build)
    if feed_url is not None or public_ed_key is not None:
        bundle.validate_url(feed_url)
        bundle.validate_key(public_ed_key)
    # Keep the staged copy outside the build tree and invisible at the output
    # path until both executables pass without access to SwiftPM resources.
    with tempfile.TemporaryDirectory(prefix=".lil-code-", dir=output.parent) as stage:
        with tempfile.TemporaryDirectory(prefix="lil-code-package-") as scratch:
            root = Path(scratch).resolve()
            helper.export_source(revision, root)
            macos = root / "macos"
            verify_pin(macos)
            env = helper.build_env(root)
            executable, helper_version = helper.build(root, env)
            subprocess.run([macos / "Scripts/build-app", "lil-code", "--distribution"],
                           cwd=macos, env=env, check=True)
            verify_pin(macos)
            source = macos / ".build" / bundle.APP
            bundle.distribution_info(source)
            subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", source], check=True)
            product = Path(stage) / "product"
            product.mkdir(mode=0o700)
            app = product / bundle.APP
            bundle.copy_bundle(source, app)
            manifest = bundle.assemble(app, executable, helper_version, revision, version, build,
                                       previous_build, feed_url, public_ed_key)
            (product / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        require(not root.exists(), "Build tree remains available to the packaged app")
        bundle.verify_package(product)
        review.smoke(app, revision)
        helper.smoke(app / bundle.HELPER, helper_version)
        require(bundle.verify_package(product) == manifest, "Smoke checks changed the package")
        product.rename(bundle.check_output(output))
    print(f"Verified Lil Code {version} ({build}), helper {helper_version}, revision {revision}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--revision", required=True, help="full reviewed commit ID")
    parser.add_argument("--version", required=True, help="marketing version such as 0.1.0")
    parser.add_argument("--build", required=True)
    parser.add_argument("--previous-build", required=True, help="0 for the first build")
    parser.add_argument("--output", type=Path, required=True, help="new directory outside the repository")
    parser.add_argument("--feed-url", help="preview appcast HTTPS URL")
    parser.add_argument("--public-ed-key", help="matching Sparkle public Ed25519 key")
    try:
        package(**vars(parser.parse_args()))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        parser.error(str(error))
