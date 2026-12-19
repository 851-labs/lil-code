"""Validate public preview settings before the signed job receives Apple credentials."""

import argparse
import os
from pathlib import Path
from types import SimpleNamespace

import appcast
import bundle
import notary
import package


def prepare(output: Path):
    env = os.environ
    revision = env["REVIEWED_REVISION"]
    version, build, previous = env["PREVIEW_VERSION"], env["PREVIEW_BUILD"], env["PREVIOUS_BUILD"]
    bundle.validate_version(revision, version, build, previous)
    bundle.require(revision == env["GITHUB_SHA"], "Dispatch and reviewed revisions differ")
    feed, prefix = env["PREVIEW_FEED_URL"], env["PREVIEW_DOWNLOAD_PREFIX"]
    key = env["SPARKLE_PUBLIC_ED_KEY"]
    bundle.validate_url(feed)
    bundle.validate_url(prefix, prefix=True)
    bundle.validate_key(key)
    notary.require_gatekeeper()
    args = SimpleNamespace(feed_url=feed, public_key=key, download_prefix=prefix)
    # Reject stale dispatches before Apple submission. Recheck at signing and handoff.
    appcast.check_previous(args, int(previous))
    package.package(revision, version, build, previous, output, feed, key)
    expected = dict(revision=revision, version=version, build=int(build), previousBuild=int(previous),
                    feedURL=feed, publicEDKey=key)
    actual = bundle.verify_package(output)
    bundle.require(all(actual[k] == value for k, value in expected.items()),
                   "Package does not match the approved release inputs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    prepare(parser.parse_args().output)
