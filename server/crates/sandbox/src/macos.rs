//! macOS sandbox-exec launch. Only a verified native Claude binary can
//! receive the system login parameters and Keychain permissions.
mod policy;

use crate::{ClaudeLogin, Launch, Network, launcher, paths::Paths};
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Stdio};
use tokio::process::Command;

pub(super) fn command(paths: &Paths, launch: Launch) -> Result<Command> {
    const PROGRAM: &str = "/usr/bin/sandbox-exec";
    ensure!(
        Path::new(PROGRAM).is_file(),
        "macOS sandbox-exec is unavailable"
    );
    let native_login = launch == Launch::Claude(ClaudeLogin::Keychain);
    if native_login {
        verify_native_claude(&paths.executable)?;
    }

    let mut cmd = launcher(PROGRAM, paths);
    for (name, path) in [
        ("HOME", &paths.home),
        ("CHECKOUT", &paths.cwd),
        ("PROGRAM", &paths.executable),
    ] {
        let path = path
            .to_str()
            .context("macOS sandbox requires UTF-8 paths")?;
        cmd.arg("-D").arg(format!("{name}={path}"));
    }
    if native_login {
        bind_login(&mut cmd)?;
    }
    cmd.arg("-p").arg(policy::profile(launch));

    if matches!(
        launch,
        Launch::Codex {
            network: Network::Enabled,
            ..
        }
    ) {
        cmd.env("CODEX_CA_CERTIFICATE", "/private/etc/ssl/cert.pem")
            .env("SSL_CERT_FILE", "/private/etc/ssl/cert.pem");
    }
    Ok(cmd)
}

// HOME and USER select the login Keychain. The sandbox profile keeps its
// private HOME parameter and allows writes only to scratch.
fn bind_login(cmd: &mut Command) -> Result<()> {
    let db = std::env::home_dir()
        .context("No user home")?
        .canonicalize()?
        .join("Library/Keychains/login.keychain-db");
    cmd.arg("-D").arg(format!(
        "LOGIN_DB={}",
        db.to_str().context("Invalid keychain path")?
    ));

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

    Ok(())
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
