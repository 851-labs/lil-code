//! Build process commands for a trusted executable and one local checkout.
//!
//! The supervisor selects arguments, adds credentials and connects pipes.
//! Child tools share the resulting process permissions and environment.
//! Network access applies to the entire process tree.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod paths;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;

use anyhow::Result;
use paths::Paths;
use std::{fs::DirBuilder, io, os::unix::fs::DirBuilderExt, path::Path, process::Stdio};
use tokio::process::Command;

pub use paths::{contains, overlaps, private_dir};

/// Exact arguments reserved for the native Claude launcher. This mode
/// requires a private, empty, read-only scratch checkout. With networking
/// enabled on macOS, only a verified native binary may access the login
/// Keychain through this mode.
pub const CLAUDE_ARGS: &[&str] = &["--restricted", "--strict-mcp-config"];

/// Prepare a sandboxed command without spawning the child.
///
/// All paths must be absolute. The account home must be private and disjoint
/// from the checkout. Set `edit` to grant checkout writes and `network` to
/// permit networking. Only pass a trusted executable and supervisor-selected
/// arguments. The `app-server`, `acp` and [`CLAUDE_ARGS`] modes activate
/// provider-specific permissions. No inherited environment is passed on.
///
/// Returns an error for unsafe grants or an absent platform launcher. An
/// unavailable sandbox at spawn time also fails without a host fallback.
pub fn command(
    executable: &Path,
    args: &[&str],
    cwd: &Path,
    home: &Path,
    edit: bool,
    network: bool,
) -> Result<Command> {
    let paths = Paths::validate(executable, cwd, home, edit, args == CLAUDE_ARGS)?;
    let mut cmd = platform::command(&paths, args, edit, network)?;

    // Create exactly one level. Never follow links left by previous runs.
    for (var, name) in [
        ("TMPDIR", "tmp"),
        ("CODEX_HOME", ".codex"),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_CACHE_HOME", ".cache"),
        ("XDG_STATE_HOME", ".state"),
        ("XDG_DATA_HOME", ".data"),
    ] {
        let directory = paths.home.join(name);
        if let Err(e) = DirBuilder::new().mode(0o700).create(&directory)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        private_dir(&directory)?;
        cmd.env(var, directory);
    }
    cmd.arg(paths.executable).args(args);
    Ok(cmd)
}

// Initialize each launcher identically before adding platform-only variables.
fn launcher(program: &str, paths: &Paths) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(&paths.cwd)
        .env_clear()
        .env("HOME", &paths.home)
        .env("PATH", "/usr/bin:/bin:/opt/homebrew/bin")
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
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    cmd
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod platform {
    use super::{Command, Paths, Result};

    pub(super) fn command(_: &Paths, _: &[&str], _: bool, _: bool) -> Result<Command> {
        anyhow::bail!("Provider sandbox unavailable on this platform")
    }
}
