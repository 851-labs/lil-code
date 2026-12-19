//! Claude Code owns a separate Linux login. The unmodified binary must be
//! able to replace refreshed credentials atomically. A read-only copy can
//! invalidate an active session. No Lil Code process reads the login file.

use crate::{overlaps, paths::Paths, private_dir};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use tokio::process::Command;

const DIRECTORY: &str = ".local/share/lil-code/claude";
const MOUNT: &str = "/run/lil-code-claude";

#[cfg(test)]
mod tests;

// Ignore ambient provider variables, including CLAUDE_CONFIG_DIR.
fn login_directory() -> Result<PathBuf> {
    let home = std::env::home_dir()
        .context("reauth_required")?
        .canonicalize()?;
    Ok(home.join(DIRECTORY))
}

/// Protect the dedicated sign-in and its parents from project and profile
/// access, even before the first sign-in. The input is a canonical directory.
pub fn overlaps_login(path: &Path) -> bool {
    let Ok(login) = login_directory() else {
        return false;
    };
    path.starts_with(&login)
        || login.starts_with(path)
        || (login.exists() && path.exists() && overlaps(path, &login).unwrap_or(true))
}

pub(super) fn grant(cmd: &mut Command, paths: &Paths) -> Result<()> {
    native_binary(&paths.executable).context("Expected a trusted native Claude Code executable")?;
    let source = login_directory()?;
    check_directory(&source).context("reauth_required")?;
    mount(cmd, paths, &source)
}

fn native_binary(path: &Path) -> Result<()> {
    // Linux has no macOS code-signing check. Trust in this exact binary is
    // granted by the owner at launch. Reject wrappers and writable images.
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.mode() & 0o111 != 0 && meta.mode() & 0o6022 == 0);
    ensure!(meta.uid() == 0 || meta.uid() == rustix::process::geteuid().as_raw());
    let mut magic = [0; 4];
    File::open(path)?.read_exact(&mut magic)?;
    ensure!(&magic == b"\x7fELF");
    Ok(())
}

fn check_directory(source: &Path) -> Result<()> {
    let uid = rustix::process::geteuid().as_raw();
    private_dir(source)?;
    ensure!(source.canonicalize()? == source);
    // No symlinked or shared writable ancestors under the user's home.
    for part in source
        .ancestors()
        .skip(1)
        .take(Path::new(DIRECTORY).components().count())
    {
        let meta = part.symlink_metadata()?;
        ensure!(meta.is_dir() && meta.uid() == uid && meta.mode() & 0o022 == 0);
    }
    let login = source.join(".credentials.json").symlink_metadata()?;
    ensure!(login.is_file() && login.nlink() == 1 && login.uid() == uid);
    ensure!(login.mode() & 0o777 == 0o600);
    Ok(())
}

fn mount(cmd: &mut Command, paths: &Paths, source: &Path) -> Result<()> {
    for path in [&paths.home, &paths.cwd, &paths.executable] {
        ensure!(
            !overlaps(path, source)?
                && !path.starts_with(MOUNT)
                && !Path::new(MOUNT).starts_with(path),
            "Claude sign-in must be separate from the executable and worker"
        );
    }
    // Keep the entire provider transaction in its own private directory.
    // A single file bind would prevent the CLI from renaming a replacement.
    cmd.arg("--bind")
        .arg(source)
        .arg(MOUNT)
        .env("CLAUDE_CONFIG_DIR", MOUNT)
        .env("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1");
    Ok(())
}
