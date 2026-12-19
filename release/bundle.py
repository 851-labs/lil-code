"""Shared validation for Lil Code packaging, signing and update staging."""

import base64
import hashlib
import json
import os
import plistlib
import re
import shutil
import subprocess
from pathlib import Path
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[1]
APP = "Lil Code.app"
BUNDLE_ID = "com.dylanplayer.lil-code"
HELPER_ID = BUNDLE_ID + ".helper"
SPARKLE = "2.11.0"
MINIMUM = "15.0"
SPARKLE_SETTINGS = {
    "SURequireSignedFeed": True,
    "SURequireFeedBundleIdentifier": True,
    "SUVerifyUpdateBeforeExtraction": True,
    "SUSignedFeedFailureExpirationInterval": 0,
    "SUAllowsAutomaticUpdates": False,
    "SUAllowsKeyRotationBeforeExtraction": False,
    "SUAllowsPackageUpdates": False,
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_output(path: Path) -> Path:
    require(not path.is_symlink(), "Output must not be a symbolic link")
    path = path.resolve()
    require(ROOT != path and ROOT not in path.parents, "Keep artifacts outside the repository")
    require(path.parent.is_dir(), "Create the parent directory first")
    require(not path.exists(), "Choose a new output directory")
    return path


def validate_url(value: str, rehearsal: bool = False, prefix: bool = False) -> None:
    """Accept a canonical HTTPS path, never credentials, fragments or redirects."""
    require(isinstance(value, str) and value.isascii() and value.isprintable(), "Invalid URL")
    url = urlsplit(value)
    require(url.scheme == "https" and value == "https://" + url.netloc + url.path,
            "Expected a plain HTTPS URL")
    labels = url.netloc.split(".")
    require(len(labels) >= 2 and len(url.netloc) <= 253
            and all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", x) for x in labels)
            and re.fullmatch(r"[a-z]{2,63}", labels[-1]), "Expected a public DNS name")
    if rehearsal:
        require(labels[-1] == "invalid", "Rehearsals require an .invalid host")
    else:
        require(labels[-1] not in {"invalid", "localhost", "local", "internal", "example", "test"},
                "Reserved hosts cannot be used for releases")
    require(url.path.startswith("/") and url.path.endswith("/") == prefix, "Invalid URL path")
    parts = url.path[1:].split("/")
    if prefix:
        parts.pop()
    require(all(part not in {".", ".."} and re.fullmatch(r"[a-zA-Z0-9._~-]+", part)
                for part in parts), "Unsafe URL path")


def validate_key(value: str) -> None:
    require(isinstance(value, str), "Missing Sparkle public key")
    raw = base64.b64decode(value, validate=True)
    require(len(raw) == 32 and any(raw) and base64.b64encode(raw).decode() == value,
            "Expected a canonical base64 Sparkle public key")


def validate_version(revision: str, version: str, build: str, previous_build: str) -> None:
    require(isinstance(revision, str) and re.fullmatch(r"[a-f0-9]{40}", revision),
            "Use the full lowercase Git commit ID")
    number = r"(?:0|[1-9][0-9]{0,8})"
    require(isinstance(version, str) and re.fullmatch(rf"{number}\.{number}\.{number}", version),
            "Use three decimal components for the marketing version")
    require(all(isinstance(x, str) and re.fullmatch(number, x) for x in (build, previous_build))
            and int(build) > int(previous_build), "Build must exceed the previous build")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_plist(path: Path) -> dict:
    with path.open("rb") as stream:
        data = plistlib.load(stream)
    require(isinstance(data, dict), "Invalid property list")
    return data


def distribution_info(app: Path) -> dict:
    """Check the product before modifying its metadata or signing any nested code."""
    contents = app / "Contents"
    path = contents / "Info.plist"
    require(app.name == APP and app.is_dir() and not app.is_symlink()
            and not contents.is_symlink() and not path.is_symlink()
            and path.is_file() and path.stat().st_nlink == 1,
            "Expected a standalone Lil Code.app distribution bundle")
    info = read_plist(path)
    require(info.get("CFBundleIdentifier") == BUNDLE_ID
            and info.get("CFBundleName") == info.get("CFBundleDisplayName") == "Lil Code"
            and info.get("CFBundleExecutable") == "lil-code"
            and info.get("CFBundlePackageType") == "APPL"
            and info.get("LSMinimumSystemVersion") == MINIMUM,
            "Expected the Lil Code distribution identity for macOS 15")
    return info


def update_settings(feed_url, public_key) -> dict:
    if feed_url is None and public_key is None:
        return {}
    validate_url(feed_url, rehearsal=isinstance(feed_url, str)
                 and (urlsplit(feed_url).hostname or "").endswith(".invalid"))
    validate_key(public_key)
    return {**SPARKLE_SETTINGS, "SUFeedURL": feed_url, "SUPublicEDKey": public_key}


def configure_updates(app: Path, feed_url: str, public_key: str) -> None:
    """Configure only a disposable copy before signing. Never mutate development products."""
    path = app / "Contents/Info.plist"
    info = distribution_info(app)
    require(not any(k.startswith("SU") for k in info), "Unexpected existing update settings")
    info.update(update_settings(feed_url, public_key))
    path.write_bytes(plistlib.dumps(info))


def inspect_binary(path: Path, *, client=False, sparkle=False) -> str:
    """Check the loader will find all code without a checkout or Homebrew."""
    require(path.is_file() and not path.is_symlink() and os.access(path, os.X_OK),
            f"Missing executable {path.name}")
    archs = subprocess.check_output(["/usr/bin/lipo", "-archs", path], text=True).split()
    require("arm64" in archs if sparkle else archs == ["arm64"],
            f"Expected arm64 executable {path.name}")
    commands = subprocess.check_output(["/usr/bin/otool", "-arch", "arm64", "-l", path], text=True)

    def field(name):
        match = re.search(rf"^\s*{name}\s+(\S+)$", commands, re.MULTILINE)
        require(match, f"Missing {name} on {path.name}")
        return match.group(1)

    require(field("platform") in {"MACOS", "1"}, f"Expected macOS binary {path.name}")
    minimum = field("minos")
    require(tuple(map(int, minimum.split("."))) <= (15, 0) if sparkle else minimum == MINIMUM,
            f"Unexpected deployment target on {path.name}")
    linked = re.findall(r"^\s*name (.+?) \(offset \d+\)$", commands, re.MULTILINE)
    framework = "@rpath/Sparkle.framework/Versions/B/Sparkle"
    for library in linked:
        if library == framework and (client or sparkle):
            continue
        require(library.startswith(("/System/Library/", "/usr/lib/")) and "/../" not in library,
                f"Non-system dependency on {path.name}: {library}")
    if client:
        paths = re.findall(r"^\s*path (.+?) \(offset \d+\)$", commands, re.MULTILINE)
        require(framework in linked and "@executable_path/../Frameworks" in paths,
                "Client must link the embedded Sparkle framework")
        require(int(field("sdk").split(".")[0]) >= 26, "Build Lil Code with SDK 26 or newer")
    return field("uuid")


# Signing order follows Sparkle's manual signing guide for the pinned distribution.
FRAMEWORK = Path("Contents/Frameworks/Sparkle.framework")
SPARKLE_B = FRAMEWORK / "Versions/B"
LICENSE_SHA256 = "389a4e4e9a32f059775b13a06e25a591445ba229d2838d26dd3e7c0c45127cfe"
CLIENT = Path("Contents/MacOS/lil-code")
HELPER = Path("Contents/Helpers/lil-code")


def components(app: Path):
    version = app / SPARKLE_B
    installer = version / "XPCServices/Installer.xpc"
    downloader = version / "XPCServices/Downloader.xpc"
    updater = version / "Updater.app"
    autoupdate = version / "Autoupdate"
    yield installer, installer / "Contents/MacOS/Installer", "org.sparkle-project.InstallerLauncher"
    yield downloader, downloader / "Contents/MacOS/Downloader", "org.sparkle-project.DownloaderService"
    yield autoupdate, autoupdate, "org.sparkle-project.Sparkle.Autoupdate"
    yield updater, updater / "Contents/MacOS/Updater", "org.sparkle-project.Sparkle.Updater"
    yield app / FRAMEWORK, version / "Sparkle", "org.sparkle-project.Sparkle"
    yield app / HELPER, app / HELPER, HELPER_ID
    yield app, app / CLIENT, BUNDLE_ID


def check_layout(app: Path) -> dict:
    info = distribution_info(app)
    framework = app / FRAMEWORK
    aliases = {framework / "Versions/Current": "B"}
    for name in ("Autoupdate", "Resources", "Sparkle", "Updater.app", "XPCServices",
                 "Headers", "PrivateHeaders", "Modules"):
        aliases[framework / name] = "Versions/Current/" + name
    binaries = {binary for _, binary, _ in components(app)}
    for path in app.rglob("*"):
        if path.is_symlink():
            require(path in aliases and os.readlink(path) == aliases[path] and path.exists(),
                    f"Unexpected bundle link {path.name}")
        elif not path.is_dir():
            require(path.is_file() and path.stat().st_nlink == 1, "Unexpected file in app")
            require(os.access(path, os.X_OK) == (path in binaries),
                    f"Unexpected executable permissions on {path.name}")
    require(all((framework / name).is_symlink() for name in
                ("Versions/Current", "Sparkle", "Resources", "Autoupdate", "Updater.app", "XPCServices")),
            "Broken Sparkle framework layout")
    require(all(binary.is_file() for binary in binaries), "Missing nested executable")
    require({p.name for p in (app / "Contents/Helpers").iterdir()} == {"lil-code"},
            "Expected only the matching Rust helper")
    require(any(p.is_file() and sha256(p) == LICENSE_SHA256
                for p in (app / "Contents/Resources").glob("Sparkle*")),
            "Missing Sparkle 2.11.0 license")
    return info


def copy_bundle(source: Path, destination: Path) -> None:
    """Keep framework links, permissions and data, leaving Finder metadata at the source."""
    require(source.is_dir() and not source.is_symlink(), "Missing bundle or unsafe bundle path")
    require(not destination.exists() and not destination.is_symlink(), "Refusing to merge bundles")
    subprocess.run(["/usr/bin/ditto", "--noextattr", "--norsrc", source, destination], check=True)
    # Finder type/creator bytes can survive ditto even with --noextattr.
    # Touch only the private copy and never follow a link to the original.
    for name in ("com.apple.FinderInfo", "com.apple.ResourceFork"):
        subprocess.run(["/usr/bin/xattr", "-drs", name, destination], check=True)


def signing_error(item: Path, error: subprocess.CalledProcessError) -> ValueError:
    """Classify known failures. Never expose raw codesign diagnostics or paths."""
    stderr = error.stderr or ""
    if isinstance(stderr, bytes):
        stderr = stderr.decode("utf-8", errors="replace")
    patterns = (
        (("resource fork", "finder information"), "Use a private temporary directory outside synced folders."),
        (("unable to build chain", "cssmerr_tp_not_trusted"), "Certificate chain is not trusted."),
        (("cssmerr_tp_cert_expired", "certificate has expired"), "Signing certificate has expired."),
        (("cssmerr_tp_cert_revoked", "certificate has been revoked"), "Signing certificate was revoked."),
        (("interaction is not allowed", "errsecinteractionnotallowed", "errsecauthfailed", "-25308"),
         "Noninteractive keychain access failed."),
        (("no identity found", "could not be found in the keychain", "errsecitemnotfound"),
         "Signing identity was not found."),
        (("timestamp service", "timestamp could not", "timestamp server"), "Secure timestamping failed."),
        (("errsecinternalcomponent",), "Security framework internal error."),
    )
    reason = next((message for matches, message in patterns if any(m in stderr.lower() for m in matches)),
                  "Unclassified signing error.")
    return ValueError(f"codesign failed on {item.name} (status {error.returncode}). {reason}")


def sign(app: Path, identity: str = "-", keychain: Path = None) -> None:
    """Use ad hoc signing unless an exact certificate and isolated keychain are supplied."""
    check_layout(app)
    flags = ["--force", "--sign", identity]
    if identity == "-":
        require(keychain is None, "Ad hoc signing never uses a keychain")
    else:
        require(re.fullmatch(r"[0-9A-F]{40}", identity) and keychain is not None
                and keychain.is_file() and not keychain.is_symlink(), "Missing signing identity")
        flags += ["--keychain", keychain, "--options", "runtime", "--timestamp"]
    for item, _, identifier in components(app):
        extra = ["--preserve-metadata=entitlements"] if item.name == "Downloader.xpc" else []
        try:
            subprocess.run(["/usr/bin/codesign", *flags, "--identifier", identifier, *extra, item],
                           check=True, capture_output=True)
        except subprocess.CalledProcessError as error:
            raise signing_error(item, error) from None


def verify_signature(item: Path, identifier: str, team_id: str = None) -> None:
    requirement = f'identifier "{identifier}"'
    if team_id is not None:
        require(re.fullmatch(r"[A-Z0-9]{10}", team_id), "Invalid Developer ID team")
        requirement += (
            " and anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
            f' and certificate leaf[subject.OU] = "{team_id}"'
        )
    subprocess.run(["/usr/bin/codesign", "--verify", "--strict", "--all-architectures",
                    "-R=" + requirement, item], check=True, capture_output=True)
    result = subprocess.run(["/usr/bin/codesign", "--display", "--verbose=4", "--entitlements",
                             "-", "--xml", item], check=True, capture_output=True)
    details = result.stderr.decode().splitlines()
    require(not result.stdout or plistlib.loads(result.stdout) == {},
            f"Unexpected entitlements on {item.name}")
    if team_id is None:
        require("Signature=adhoc" in details, f"Expected ad hoc signature on {item.name}")
    else:
        require(f"TeamIdentifier={team_id}" in details
                and any(line.startswith("Timestamp=") for line in details)
                and any(line.startswith("CodeDirectory ") and "runtime" in line for line in details),
                f"Missing team, timestamp or hardened runtime on {item.name}")


def verify(app: Path, team_id: str = None) -> dict:
    """Inspect code without executing it, including in the credentialed signing job."""
    info = check_layout(app)
    revision = info.get("LilCodeSourceRevision")
    version = info.get("CFBundleShortVersionString")
    build = info.get("CFBundleVersion")
    previous = info.get("LilCodePreviousBuild")
    validate_version(revision, version, build, previous)
    helper_version = info.get("LilCodeHelperVersion")
    require(isinstance(helper_version, str) and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", helper_version),
            "Missing helper version")
    feed, key = info.get("SUFeedURL"), info.get("SUPublicEDKey")
    if team_id is not None:
        validate_url(feed)
    expected = update_settings(feed, key)
    actual = {k: v for k, v in info.items() if k.startswith("SU")}
    require(actual == expected and all(type(actual[k]) is type(v) for k, v in expected.items()),
            "Unexpected Sparkle update policy")
    sparkle = read_plist(app / SPARKLE_B / "Resources/Info.plist")
    require(sparkle.get("CFBundleShortVersionString") == SPARKLE, "Unexpected Sparkle version")
    uuids = {}
    for item, binary, identifier in components(app):
        verify_signature(item, identifier, team_id)
        uuids[identifier] = inspect_binary(binary, client=identifier == BUNDLE_ID,
                                           sparkle=identifier.startswith("org.sparkle-project."))
    require(uuids[HELPER_ID] == info.get("LilCodeHelperUUID"), "Mismatched helper build")
    subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", app],
                   check=True, capture_output=True)
    return {
        "revision": revision, "version": version, "build": int(build), "previousBuild": int(previous),
        "bundleIdentifier": BUNDLE_ID, "helperVersion": helper_version,
        "appUUID": uuids[BUNDLE_ID], "helperUUID": uuids[HELPER_ID],
        "appSHA256": sha256(app / CLIENT), "helperSHA256": sha256(app / HELPER),
        "sparkleVersion": SPARKLE, "feedURL": feed, "publicEDKey": key,
    }


def verify_package(package: Path) -> dict:
    path = package / "manifest.json"
    require(package.is_dir() and not package.is_symlink() and not path.is_symlink()
            and path.is_file() and path.stat().st_size <= 16384, "Missing or unsafe package manifest")
    manifest = json.loads(path.read_bytes())
    actual = verify(package / APP)
    require(actual == manifest and all(type(manifest[k]) is type(v) for k, v in actual.items()),
            "Package differs from its manifest")
    return actual


def assemble(app: Path, executable: Path, helper_version: str, revision: str,
             version: str, build: str, previous_build: str, feed_url=None, public_ed_key=None) -> dict:
    """Modify only a new copy after both products have built successfully."""
    validate_version(revision, version, build, previous_build)
    info_path = app / "Contents/Info.plist"
    info = distribution_info(app)
    require(not any(key.startswith("SU") for key in info), "Unexpected existing update settings")
    inspect_binary(app / CLIENT, client=True)
    helper_uuid = inspect_binary(executable)
    target = app / HELPER
    target.parent.mkdir()
    shutil.copy(executable, target)
    require(sha256(target) == sha256(executable), "Helper copy differs from its build")
    info.update(CFBundleShortVersionString=version, CFBundleVersion=build,
                LilCodeSourceRevision=revision, LilCodePreviousBuild=previous_build,
                LilCodeHelperVersion=helper_version, LilCodeHelperUUID=helper_uuid,
                **update_settings(feed_url, public_ed_key))
    info_path.write_bytes(plistlib.dumps(info))
    sign(app)
    return verify(app)
