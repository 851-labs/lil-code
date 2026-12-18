//! macOS sandbox-exec policy. Paths are supplied as named parameters.
use crate::{CLAUDE_ARGS, launcher, paths::Paths};
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Stdio};
use tokio::process::Command;

pub(super) fn command(paths: &Paths, args: &[&str], edit: bool, network: bool) -> Result<Command> {
    let Paths {
        executable,
        cwd,
        home,
    } = paths;
    let native_login = args == CLAUDE_ARGS && network;
    const PROGRAM: &str = "/usr/bin/sandbox-exec";
    ensure!(
        Path::new(PROGRAM).is_file(),
        "macOS sandbox-exec is unavailable"
    );
    // The profile is static. -D passes even quotes and parentheses as data.
    // Import only dyld startup rules, avoiding general file and IPC access.
    let mut policy = String::from(
        r##"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-fork)
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata
    (path-ancestors (param "HOME"))
    (path-ancestors (param "PROGRAM"))
    (path-ancestors (param "CHECKOUT"))
    (subpath "/opt/homebrew/opt" "/opt/homebrew/Cellar"))
(allow file-read* file-map-executable process-exec
    (subpath "/usr/bin" "/bin" "/usr/lib" "/System/Library")
    (literal (param "PROGRAM"))
    (subpath (param "HOME"))
    (subpath (param "CHECKOUT"))
    (literal "/opt/homebrew/bin/node")
    (regex #"^/opt/homebrew/Cellar/node/[^/]+/bin/node$"))
(allow file-read* file-map-executable
    (regex #"^/opt/homebrew/Cellar/[^/]+/[^/]+/lib/[^/]+\.dylib$"))
(allow file-read*
    (regex #"^/opt/homebrew/etc/openssl(@[0-9\.]+)?/openssl\.cnf$")
    (literal "/private/var/select/sh" "/dev/urandom" "/dev/random" "/dev/null")
    (subpath "/usr/share"))
(allow file-write-data (literal "/dev/null"))
(allow file-write* (subpath (param "HOME")))
"##,
    );
    if edit {
        // Match the directory, its descendants and the worktree pointer
        // itself, including nested repositories and case-insensitive names.
        policy.push_str(
            r##"
(allow file-write* (subpath (param "CHECKOUT")))
(deny file-write* file-link (regex #"/\.[gG][iI][tT](/|$)"))
"##,
        );
    }
    // Codex consults macOS managed configuration before config/read. Allow
    // resolution of /etc and synchronization of the one preferences domain.
    // This does not grant access to user login files or the keychain.
    if args.first() == Some(&"app-server") {
        policy.push_str(
            r#"
(allow file-read-metadata (literal "/etc"))
(allow mach-lookup (global-name "com.apple.cfprefsd.agent" "com.apple.cfprefsd.daemon"))
(allow ipc-posix-shm-read* (ipc-posix-name-prefix "apple.cfprefs."))
(allow user-preference-read (preference-domain "com.openai.codex"))
"#,
        );
    }
    if native_login {
        // macOS requires both Security IPC and read access to the login
        // Keychain. Only the official native CLI and Apple's security tool
        // may execute in this sandbox. Never grant this to a CLI wrapper.
        verify_native_claude(executable)?;
        policy.push_str(
            r#"
(allow mach-lookup (global-name "com.apple.securityd.xpc" "com.apple.SecurityServer" "com.apple.securityd.general"))
(allow file-read* (literal "/private/var/run/systemkeychaincheck.done" (param "LOGIN_DB")))
(deny process-exec (require-not (require-any (literal (param "PROGRAM")) (literal "/usr/bin/security"))))
"#,
        );
    }
    // The supported OpenCode ACP runner starts its own password-protected
    // child service. Keep its listening permission on loopback only. A Codex
    // worker never needs this grant, even with outbound access enabled.
    if args == ["acp"] && network {
        policy.push_str(
            r#"
(allow network-bind network-inbound (local tcp "localhost:*"))
"#,
        );
    }
    if network {
        policy.push_str(r#"
(allow file-read-metadata (literal "/var" "/etc"))
(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))
(allow mach-lookup (global-name "com.apple.dnssd.service" "com.apple.networkd" "com.apple.trustd"))
(allow file-read* (literal "/private/etc/hosts" "/private/etc/resolv.conf" "/private/etc/ssl/cert.pem"))
"#);
    }
    let mut cmd = launcher(PROGRAM, paths);
    for (name, path) in [("HOME", home), ("CHECKOUT", cwd), ("PROGRAM", executable)] {
        let path = path
            .to_str()
            .context("macOS sandbox requires UTF-8 paths")?;
        cmd.arg("-D").arg(format!("{name}={path}"));
    }
    if native_login {
        let db = std::env::home_dir()
            .context("No user home")?
            .canonicalize()?
            .join("Library/Keychains/login.keychain-db");
        cmd.arg("-D").arg(format!(
            "LOGIN_DB={}",
            db.to_str().context("Invalid keychain path")?
        ));
    }
    cmd.args(["-p", &policy]);

    if args.first() == Some(&"app-server") && network {
        cmd.env("CODEX_CA_CERTIFICATE", "/private/etc/ssl/cert.pem")
            .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem");
    }

    if native_login {
        // The native CLI selects the macOS login Keychain by HOME and USER.
        // This changes only those labels. The sandbox permits writes to
        // scratch and denies access to the rest of the real home.
        let user = std::process::Command::new("/usr/bin/id")
            .arg("-un")
            .env_clear()
            .output()?;
        ensure!(user.status.success(), "Missing local user");
        let user = std::str::from_utf8(&user.stdout)?.trim();
        ensure!(!user.is_empty(), "Missing local user");
        cmd.env("HOME", std::env::home_dir().context("No user home")?)
            .env("USER", user)
            .env("LOGNAME", user);
    }
    Ok(cmd)
}

// A wrapper with the right command-line flags must never receive login access.
fn verify_native_claude(executable: &Path) -> Result<()> {
    const REQUIREMENT: &str = r#"-R=anchor apple generic and identifier "com.anthropic.claude-code" and certificate leaf[subject.O] = "Anthropic PBC""#;
    let valid = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", REQUIREMENT])
        .arg(executable)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(
        valid.success(),
        "A signed native Claude Code executable is required"
    );
    Ok(())
}
