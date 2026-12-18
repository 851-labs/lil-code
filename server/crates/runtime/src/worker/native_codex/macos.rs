//! A native Codex process can access the login through a temporary read-only
//! symlink. The trusted executable is the sole image allowed to run.
use anyhow::{Context, Result};
use std::{fs, io, path::Path};
use tokio::process::Command;

pub(super) fn platform(
    exe: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
    login: &Path,
) -> Result<Command> {
    use std::os::unix::fs::symlink;
    let link = home.join(".codex/auth.json");
    if let Err(e) = symlink(login, &link)
        && (e.kind() != io::ErrorKind::AlreadyExists || fs::read_link(&link)? != login)
    {
        return Err(e.into());
    }
    // Only the configured native image can be exec'd. No fork, shell,
    // keychain service, checkout mount, or read grant for the user's home.
    let mut policy = String::from(
        r#"
(version 1)
(deny default)
(import "dyld-support.sb")
(allow process-exec (literal (param "PROGRAM")))
(deny process-fork)
(allow signal (target self))
(allow sysctl-read)
(allow file-read-metadata
    (path-ancestors (param "PROGRAM"))
    (path-ancestors (param "HOME"))
    (path-ancestors (param "WORK"))
    (path-ancestors (param "LOGIN"))
    (literal "/etc"))
(allow file-read* file-map-executable
    (literal (param "PROGRAM"))
    (subpath "/usr/lib" "/System/Library"))
(allow file-read*
    (literal (param "LOGIN") "/dev/null" "/dev/urandom" "/dev/random")
    (subpath (param "WORK") (param "HOME") "/usr/share"))
(allow file-write* (subpath (param "HOME")))
(deny file-write* (literal (param "LOGIN")))
(allow file-write-data (literal "/dev/null"))
(allow mach-lookup (global-name "com.apple.cfprefsd.agent" "com.apple.cfprefsd.daemon"))
(allow ipc-posix-shm-read* (ipc-posix-name-prefix "apple.cfprefs."))
(allow user-preference-read (preference-domain "com.openai.codex"))
"#,
    );
    if network {
        policy.push_str(r#"
(allow file-read-metadata (literal "/var"))
(allow network-outbound (remote ip) (literal "/private/var/run/mDNSResponder"))
(allow mach-lookup (global-name "com.apple.dnssd.service" "com.apple.networkd" "com.apple.trustd"))
(allow file-read* (literal "/private/etc/hosts" "/private/etc/resolv.conf" "/private/etc/ssl/cert.pem"))
"#);
    }
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.env_clear();
    for (name, path) in [
        ("PROGRAM", exe),
        ("HOME", home),
        ("WORK", cwd),
        ("LOGIN", login),
    ] {
        cmd.arg("-D").arg(format!(
            "{name}={}",
            path.to_str().context("Invalid worker path")?
        ));
    }
    if network {
        // Point rustls at Apple's public CA bundle without opening Keychain.
        cmd.env("CODEX_CA_CERTIFICATE", "/private/etc/ssl/cert.pem")
            .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem");
    }
    cmd.args(["-p", &policy]);
    Ok(cmd)
}
