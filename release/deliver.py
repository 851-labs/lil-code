"""Re-encrypt one verified Mac handoff for the protected environment's operator."""

import base64
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from types import SimpleNamespace
from zipfile import ZIP_STORED, ZipFile

import appcast
import bundle
import open_handoff
from bundle import require

REPO = "851-labs/lil-code"
REPO_ID = 1501584152
WORKFLOW = ".github/workflows/mac-preview.yml"
HANDOFF = "Lil-Code-Handoff.dmg"
DELIVERY = "Lil-Code-Delivery.tar.gpg"


def dispatch(env):
    inputs = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_bytes())["inputs"]
    expected = dict(GITHUB_ACTIONS="true", GITHUB_REPOSITORY=REPO, GITHUB_REPOSITORY_ID=str(REPO_ID),
                    GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REF="refs/heads/main",
                    GITHUB_REF_PROTECTED="true", RUNNER_ENVIRONMENT="github-hosted",
                    GITHUB_WORKFLOW_REF=f"{REPO}/.github/workflows/mac-delivery.yml@refs/heads/main",
                    GITHUB_WORKFLOW_SHA=inputs["revision"], GITHUB_SHA=inputs["revision"])
    require(all(env.get(k) == v for k, v in expected.items()), "Untrusted delivery runner")
    require(set(inputs) == {"revision", "run_id", "attempt", "source_revision", "version", "build",
                            "previous_build", "artifact_id", "archive_sha256", "image_sha256"},
            "Unexpected delivery input")
    args = SimpleNamespace(**inputs)
    bundle.validate_version(args.source_revision, args.version, args.build, args.previous_build)
    require(re.fullmatch("[a-f0-9]{40}", args.revision)
            and all(re.fullmatch("[1-9][0-9]{0,19}", n) for n in (args.run_id, args.attempt, args.artifact_id))
            and all(re.fullmatch("[a-f0-9]{64}", d) for d in (args.archive_sha256, args.image_sha256)),
            "Invalid delivery inputs")
    return args


def api(endpoint, archive=None):
    result = subprocess.run(["gh", "api", "--hostname", "github.com", f"repos/{REPO}/{endpoint}"],
                            stdout=archive or subprocess.PIPE, stderr=subprocess.PIPE, check=True, timeout=120)
    if archive is None:
        return json.loads(result.stdout)


def source(args):
    branch = api("branches/main")
    require(branch["protected"] is True and branch["commit"]["sha"] == args.revision,
            "Expected current protected main")
    endpoint = f"actions/runs/{args.run_id}"
    run = api(endpoint)
    require(run["id"] == int(args.run_id) and run["run_attempt"] == int(args.attempt)
            and run["repository"]["full_name"] == run["head_repository"]["full_name"] == REPO
            and run["head_sha"] == args.source_revision and run["head_branch"] == "main"
            and run["event"] == "workflow_dispatch" and run["path"] == WORKFLOW
            and run["name"] == "Mac preview" and run["status"] == "completed"
            and run["conclusion"] == "success", "Unexpected signing run")
    # The exact workflow requires protected main and only stages a sign-and-stage dispatch.
    historical = api(f"contents/{WORKFLOW}?ref={args.source_revision}")
    require(base64.b64decode(historical["content"]) == (bundle.ROOT / WORKFLOW).read_bytes(),
            "Signing workflow differs from the current reviewed workflow")
    jobs = api(f"{endpoint}/attempts/{args.attempt}/jobs")
    require(jobs["total_count"] == len(jobs["jobs"]) == 2
            and {job["name"] for job in jobs["jobs"]} == {"check", "stage"}
            and all(job["run_attempt"] == int(args.attempt) and job["head_sha"] == args.source_revision
                    and job["status"] == "completed" and job["conclusion"] == "success"
                    for job in jobs["jobs"]), "Signing checks did not pass")
    artifact = api(f"actions/artifacts/{args.artifact_id}")
    origin = artifact["workflow_run"]
    require(artifact["id"] == int(args.artifact_id) and origin["id"] == int(args.run_id)
            and origin["head_branch"] == "main" and origin["head_sha"] == args.source_revision
            and origin["repository_id"] == origin["head_repository_id"] == REPO_ID
            and artifact["name"] == f"encrypted-mac-preview-{args.run_id}-{args.attempt}"
            and artifact["expired"] is False and 0 < artifact["size_in_bytes"] <= 2 * appcast.MAX_IMAGE
            and datetime.fromisoformat(artifact["expires_at"].replace("Z", "+00:00")) > datetime.now(timezone.utc)
            and artifact["digest"] == "sha256:" + args.archive_sha256, "Unexpected signing artifact")
    return artifact["size_in_bytes"]


def fetch(args, target):
    size = source(args)
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        path = Path(tmp) / "artifact.zip"
        with path.open("xb") as archive:
            api(f"actions/artifacts/{args.artifact_id}/zip", archive)
        require(path.stat().st_size == size and bundle.sha256(path) == args.archive_sha256,
                "Artifact digest mismatch")
        with ZipFile(path) as archive:
            entry, = archive.infolist()
            require(entry.orig_filename == HANDOFF and stat.S_ISREG(entry.external_attr >> 16)
                    and entry.compress_type == ZIP_STORED and not entry.flag_bits & 1
                    and 0 < entry.file_size == entry.compress_size <= size, "Unexpected ZIP contents")
            with archive.open(entry) as src, target.open("xb") as dst:
                shutil.copyfileobj(src, dst)
        require(bundle.sha256(target) == args.image_sha256, "Unexpected handoff digest")


def recipient(directory, env):
    fingerprint = env["PREVIEW_OPERATOR_ENCRYPTION_FINGERPRINT"]
    public = base64.b64decode(env["PREVIEW_OPERATOR_PUBLIC_KEY_BASE64"], validate=True)
    require(re.fullmatch("[0-9A-F]{40}", fingerprint) and 0 < len(public) <= 32768, "Missing recipient")
    home = directory / "gnupg"
    home.mkdir(mode=0o700)
    command = ["gpg", "--no-options", "--homedir", home, "--batch", "--no-tty", "--no-autostart",
               "--disable-dirmngr", "--no-auto-key-locate", "--no-auto-key-retrieve",
               "--no-auto-key-import", "--no-default-recipient"]
    listing = subprocess.run([*command, "--with-colons", "--show-keys"], input=public,
                             check=True, capture_output=True).stdout.decode().splitlines()
    keys = [line.split(":") for line in listing if line.startswith(("pub:", "sub:", "sec:", "ssb:", "fpr:"))]
    require([key[0] for key in keys] == ["pub", "fpr", "sub", "fpr"] and keys[3][9] == fingerprint
            and keys[2][16] == "cv25519" and "e" in keys[2][11]
            and all(k[1] not in ("r", "e", "d", "i") and time.time() < int(k[6]) <= time.time() + 86400
                    for k in (keys[0], keys[2])), "Expected a single live short-lived operator key")
    subprocess.run([*command, "--import"], input=public, check=True, capture_output=True)
    return [*command, "--trust-model", "always", "--recipient", fingerprint + "!",
            "--cipher-algo", "AES256", "--force-ocb", "--compress-algo", "none", "--encrypt"]


def encrypt(command, stage, name, destination):
    names = (name, "manifest.json", "candidate.xml")
    require({p.name for p in stage.iterdir()} == set(names), "Unexpected delivery files")
    with destination.open("xb") as output, subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=output, stderr=subprocess.DEVNULL) as process:
        with process.stdin, tarfile.open(fileobj=process.stdin, mode="w|", format=tarfile.USTAR_FORMAT) as archive:
            for item in names:
                path = stage / item
                info = tarfile.TarInfo(item)
                info.size = path.lstat().st_size
                info.mode = 0o600
                require(not path.is_symlink() and path.is_file() and path.stat().st_nlink == 1
                        and info.size > 0, "Unsafe delivery file")
                with path.open("rb") as src:
                    archive.addfile(info, src)
        require(process.wait(timeout=90) == 0 and output.tell() > 0, "Encryption failed")


def deliver(args, root, env):
    output = root / DELIVERY
    require(not output.exists() and not output.is_symlink(), "Existing delivery")
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        work = Path(tmp)
        command = recipient(work, env)
        check = SimpleNamespace(image=root / HANDOFF, image_sha256=args.image_sha256, output=work / "verified",
                                revision=args.source_revision, version=args.version, build=args.build,
                                previous_build=args.previous_build, team_id=env["APPLE_TEAM_ID"],
                                public_key=env["SPARKLE_PUBLIC_ED_KEY"], feed_url=env["PREVIEW_FEED_URL"],
                                download_prefix=env["PREVIEW_DOWNLOAD_PREFIX"])
        require(not sys.stdin.isatty() and "PREVIEW_ARTIFACT_PASSWORD" not in env, "Use stdin")
        update = open_handoff.verify(check, sys.stdin.buffer.read(66))
        encrypt(command, check.output, update.filename, work / DELIVERY)
        (work / DELIVERY).rename(output)


def main():
    os.umask(0o077)
    args = dispatch(os.environ)
    root = Path(os.environ["RUNNER_TEMP"]).resolve(strict=True)
    require(subprocess.check_output(["/usr/bin/git", "rev-parse", "HEAD"], stderr=subprocess.PIPE,
                                    text=True).strip() == args.revision, "Unexpected checkout")
    if sys.argv[1:] == ["fetch"]:
        fetch(args, root / HANDOFF)
    elif sys.argv[1:] == ["encrypt"]:
        deliver(args, root, os.environ)
    else:
        raise ValueError("Unknown action")


if __name__ == "__main__":
    try:
        main()
    except Exception:
        sys.exit("Operator delivery failed. No files released.")
