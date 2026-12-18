//! Prepare a private session home and hand the configured image to the OS sandbox.
use crate::sandbox;
use anyhow::{Context, Result, ensure};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    process::Stdio,
};
use tokio::process::Command;

use super::config::configure;
#[cfg(target_os = "linux")]
use super::linux::platform;
#[cfg(target_os = "macos")]
use super::macos::platform;

// Check each directory component created beneath the trusted profile. API-key
// workers must never get the home containing the provider's login reference.
pub(in crate::worker) fn directory(path: &Path) -> Result<()> {
    if let Err(e) = fs::DirBuilder::new().mode(0o700).create(path)
        && e.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(e.into());
    }
    sandbox::private_dir(path)?;
    ensure!(
        path.canonicalize()? == path,
        "Unexpected native worker path"
    );
    Ok(())
}

/// A cancelled spawn can finish on the blocking pool. Return this guard
/// alongside the command so a dropped result also removes the login link.
pub(in crate::worker) struct LoginView(std::path::PathBuf);

impl LoginView {
    pub(in crate::worker) fn for_home(home: &Path) -> Self {
        Self(home.join(".codex/auth.json"))
    }
}

impl Drop for LoginView {
    fn drop(&mut self) {
        if self.0.is_symlink() {
            let _ = fs::remove_file(&self.0);
        }
    }
}

pub(crate) fn command(
    executable: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
) -> Result<Command> {
    // No inherited CODEX_HOME, alternative credential stores or fallback API keys.
    let owner = std::env::home_dir()
        .context("reauth_required")?
        .canonicalize()?;
    let login = owner.join(".codex/auth.json");
    let mut cmd = restricted(executable, home, cwd, network, &login)?;
    configure(&mut cmd);
    Ok(cmd)
}

pub(super) fn restricted(
    executable: &Path,
    home: &Path,
    cwd: &Path,
    network: bool,
    login: &Path,
) -> Result<Command> {
    ensure!(
        executable.is_absolute() && home.is_absolute() && cwd.is_absolute(),
        "Absolute native worker paths required"
    );
    let exe = executable.canonicalize()?;
    let source = login.parent().context("reauth_required")?;
    let meta = login.symlink_metadata().context("reauth_required")?;
    let uid = rustix::process::geteuid().as_raw();
    ensure!(
        meta.is_file()
            && meta.uid() == uid
            && meta.nlink() == 1
            && meta.mode() & 0o400 != 0
            && meta.mode() & 0o077 == 0
            && source.canonicalize()? == source,
        "reauth_required"
    );
    for dir in [home, cwd] {
        sandbox::private_dir(dir)?;
        ensure!(
            dir.canonicalize()? == dir && !sandbox::overlaps(dir, source)? && !exe.starts_with(dir),
            "Invalid native worker directory"
        );
    }
    ensure!(
        exe.is_file() && !sandbox::overlaps(home, cwd)? && fs::read_dir(cwd)?.next().is_none(),
        "Native worker requires a private empty working directory"
    );

    let private = home.join(".codex");
    let tmp = home.join("tmp");
    directory(&private)?;
    directory(&tmp)?;
    // A persisted native session may only resume inside its own private home.
    // Never load settings, hooks, skills or project instructions left there.
    for file in [
        "config.toml",
        "hooks.json",
        "AGENTS.md",
        "AGENTS.override.md",
        "instructions.md",
    ] {
        ensure!(
            matches!(
                private.join(file).symlink_metadata(),
                Err(e) if e.kind() == io::ErrorKind::NotFound
            ),
            "Untrusted native worker configuration"
        );
    }
    let mut cmd = platform(&exe, home, cwd, network, login)?;
    cmd.current_dir(cwd)
        .env("HOME", home)
        .env("CODEX_HOME", private)
        // Codex 0.178 exchanges a refresh token *before* persisting its
        // replacement (login/src/auth/manager.rs). A read-only mount alone
        // could invalidate the owner's login. These provider overrides have
        // no host or HTTP transport. Renewal stays with the owner in Codex.
        .env("CODEX_REFRESH_TOKEN_URL_OVERRIDE", "about:blank")
        .env("CODEX_REVOKE_TOKEN_URL_OVERRIDE", "about:blank")
        .env("TMPDIR", tmp)
        .env("PATH", "/nonexistent")
        .env(
            "LANG",
            if cfg!(target_os = "macos") {
                "en_US.UTF-8"
            } else {
                "C.UTF-8"
            },
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .arg(exe);
    Ok(cmd)
}
