"""Exercise the packaged client without a Swift build tree or an active account."""

import os
from pathlib import Path
import subprocess
import tempfile

import bundle
from bundle import require


SCENES = """new-thread conversation changes wide-inspector commands settings accounts
shortcuts no-sidebar approval failure compact-disconnected compact-draft compact-conversation
compact-changes compact-accounts streaming""".split()

# ImageIO decodes the real frame. Reject truncated files and blank views without
# requiring a particular display scale, appearance, or font rasterization.
CHECK_IMAGES = """
import Foundation
import ImageIO
import CoreGraphics

var checked = 0
for path in CommandLine.arguments.dropFirst() {
    let url = URL(fileURLWithPath: path)
    guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
          CGImageSourceGetType(source) as String? == "public.png",
          CGImageSourceGetCount(source) == 1,
          let image = CGImageSourceCreateImageAtIndex(source, 0, nil),
          image.width >= 640, image.height >= 400,
          let sample = CGContext(data: nil, width: 64, height: 64, bitsPerComponent: 8,
              bytesPerRow: 256, space: CGColorSpaceCreateDeviceRGB(),
              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
          let pixels = sample.data?.assumingMemoryBound(to: UInt32.self) else { exit(1) }
    sample.draw(image, in: CGRect(x: 0, y: 0, width: 64, height: 64))
    guard CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete,
          Set(UnsafeBufferPointer(start: pixels, count: 4096)).count > 8 else { exit(1) }
    checked += 1
}
print(checked)
"""


def smoke(app: Path, revision: str):
    if "GITHUB_ACTIONS" in os.environ or "RUNNER_ENVIRONMENT" in os.environ:
        expected = dict(GITHUB_ACTIONS="true", RUNNER_ENVIRONMENT="github-hosted",
                        GITHUB_REPOSITORY="851-labs/lil-code", GITHUB_EVENT_NAME="workflow_dispatch",
                        GITHUB_REF="refs/heads/main", GITHUB_REF_PROTECTED="true", GITHUB_SHA=revision,
                        GITHUB_WORKFLOW_SHA=revision,
                        GITHUB_WORKFLOW_REF="851-labs/lil-code/.github/workflows/mac-preview.yml@refs/heads/main")
        require(all(os.environ.get(k) == v for k, v in expected.items()),
                "CI app review requires the protected Mac preview dispatch")
    policy = """(version 1)(allow default)
        (deny network-outbound (remote ip "*:*"))
        (deny file-write* (subpath (param "REAL_HOME")))"""
    with tempfile.TemporaryDirectory(prefix="lil-code-review-", dir="/private/tmp") as directory:
        home = Path(directory)
        env = {"HOME": directory, "CFFIXED_USER_HOME": directory, "TMPDIR": directory,
               "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}
        marker = home / "started"
        marker.touch()
        started = marker.stat().st_mtime_ns
        try:
            command = ["/usr/bin/sandbox-exec", "-D", f"REAL_HOME={Path.home().resolve()}", "-p",
                       policy, app / bundle.CLIENT, "--review"]
            result = subprocess.run(command, cwd=home, env=env, capture_output=True, timeout=45)
            require(result.returncode == 0, "Packaged app failed its offscreen launch")
            folder = home / ".build/review"
            images = [folder / (name + ".png") for name in SCENES]
            require(folder.resolve() == folder and all(
                not p.is_symlink() and p.is_file() and p.stat().st_nlink == 1
                and p.stat().st_mtime_ns >= started and 0 < p.stat().st_size <= 32 * 1024 * 1024
                for p in images), "Missing, empty or stale app review images")
            require(len({bundle.sha256(p) for p in images}) == len(images), "Duplicate app review images")
            decoded = subprocess.run(["/usr/bin/xcrun", "swift", "-e", CHECK_IMAGES, *images],
                                     cwd=home, env=env, capture_output=True, timeout=60)
            require(decoded.returncode == 0 and decoded.stdout.strip() == str(len(images)).encode(),
                    "Invalid, blank or unchecked app review images")
        except subprocess.TimeoutExpired:
            raise ValueError("Offscreen app review timed out") from None
    print(f"Verified {len(SCENES)} offscreen views of the packaged app")
