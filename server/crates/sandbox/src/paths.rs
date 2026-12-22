//! Filesystem preconditions shared by all launchers.
use crate::{Checkout, Launch};
use anyhow::{Result, ensure};
use std::{
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

/// Return whether `parent` identifies `child` or one of its ancestors.
///
/// Pass canonical paths. Device and inode checks also handle alternate
/// mounts such as /System/Volumes/Data on macOS.
pub fn contains(parent: &Path, child: &Path) -> io::Result<bool> {
    let root = parent.metadata()?;
    for path in child.ancestors() {
        let meta = path.metadata()?;
        if (root.dev(), root.ino()) == (meta.dev(), meta.ino()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Canonicalize two existing paths and check containment in both directions.
pub fn overlaps(a: &Path, b: &Path) -> io::Result<bool> {
    let a = a.canonicalize()?;
    let b = b.canonicalize()?;
    Ok(contains(&a, &b)? || contains(&b, &a)?)
}

/// Require a real directory owned by the effective user with no group or
/// other permission bits. A final symlink is never accepted.
pub fn private_dir(path: &Path) -> Result<()> {
    let meta = path.symlink_metadata()?;
    let uid = rustix::process::geteuid().as_raw();
    ensure!(
        meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "Provider home must be a private directory owned by the server user"
    );
    Ok(())
}

// A regular file is the pointer at the root of a linked worktree. A symlink
// cannot be mounted safely by name, and a hard-linked pointer has aliases.
pub(super) fn check_metadata(meta: &std::fs::Metadata) -> Result<()> {
    ensure!(
        meta.is_dir() || (meta.is_file() && meta.nlink() == 1),
        "Unexpected .git metadata type, refusing edit access"
    );
    Ok(())
}

/// The canonical paths passed to platform policy and the child command.
pub(super) struct Paths {
    pub(super) executable: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) home: PathBuf,
}

impl Paths {
    pub(super) fn validate(
        executable: &Path,
        cwd: &Path,
        home: &Path,
        launch: Launch,
    ) -> Result<Self> {
        ensure!(
            [executable, cwd, home].iter().all(|p| p.is_absolute()),
            "Provider paths must be absolute"
        );
        private_dir(home)?;
        if launch == Launch::ProjectCommand {
            private_dir(cwd)?;
            ensure!(
                executable == Path::new("/bin/sh"),
                "Project commands require the system shell"
            );
        }
        if matches!(
            launch,
            Launch::Claude(_) | Launch::Gemini { .. } | Launch::Antigravity { .. }
        ) {
            private_dir(cwd)?;
            ensure!(
                cwd.read_dir()?.next().is_none(),
                "This provider needs a private empty scratch directory"
            );
        }
        let home = home.canonicalize()?;
        let cwd = cwd.canonicalize()?;
        let executable = executable.canonicalize()?;
        ensure!(
            executable.is_file() && cwd.is_dir(),
            "Invalid provider binary or checkout"
        );
        ensure!(
            !overlaps(&home, &cwd)?,
            "Provider home and checkout must be disjoint"
        );
        if let Some(user) = std::env::home_dir().and_then(|p| p.canonicalize().ok()) {
            ensure!(
                !contains(&home, &user)? && !contains(&cwd, &user)?,
                "Refusing to grant the entire user home"
            );
        }
        if launch.checkout() == Checkout::Edit {
            ensure!(
                !cwd.iter().any(|part| part.eq_ignore_ascii_case(".git")),
                "Cannot grant edit access inside Git metadata"
            );
            match cwd.join(".git").symlink_metadata() {
                Ok(meta) => check_metadata(&meta)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(Self {
            executable,
            cwd,
            home,
        })
    }
}
