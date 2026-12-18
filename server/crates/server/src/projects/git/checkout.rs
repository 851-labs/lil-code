//! Repository identity, revision resolution and detached worktree creation.
use super::{checked, git, run, unavailable};
use crate::error::{Error, Result};
use rustix::fs::{Mode, OFlags, open};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read},
    os::unix::{ffi::OsStrExt, fs::DirBuilderExt},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_POINTER: u64 = 8192;

pub(crate) fn pointer(path: &Path, prefix: &str) -> Result<PathBuf> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(open(path, flags, Mode::empty()).map_err(|_| unavailable())?);
    let meta = file.metadata().map_err(|_| unavailable())?;
    if !meta.is_file() || meta.len() > MAX_POINTER {
        return Err(unavailable());
    }
    let mut text = String::new();
    file.take(MAX_POINTER + 1)
        .read_to_string(&mut text)
        .map_err(|_| unavailable())?;
    if text.len() as u64 > MAX_POINTER {
        return Err(unavailable());
    }
    let target = text
        .strip_prefix(prefix)
        .ok_or_else(unavailable)?
        .trim_end_matches(['\r', '\n']);
    path.parent()
        .ok_or_else(unavailable)?
        .join(target)
        .canonicalize()
        .map_err(|_| unavailable())
}

// Avoid repository discovery above the registered folder. A .git file is
// normal for a linked worktree. Never follow a .git symlink.
pub(crate) fn repository(root: &Path, deadline: Instant) -> Result<bool> {
    match root.join(".git").symlink_metadata() {
        Ok(m) if m.is_dir() => {}
        Ok(m) if m.is_file() => {
            // A linked worktree's admin directory points back to exactly
            // this .git file. Don't run a diff against a foreign repository.
            let file = root.join(".git");
            let admin = pointer(&file, "gitdir: ")?;
            if pointer(&admin.join("gitdir"), "")? != file {
                return Err(unavailable());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound && root.is_dir() => return Ok(false),
        _ => return Err(unavailable()),
    }
    let keys = checked(
        git(root).args(["config", "--no-includes", "--name-only", "--list", "-z"]),
        deadline,
    )?;
    for key in keys.split(|&b| b == 0) {
        let key = key.to_ascii_lowercase();
        if (key.starts_with(b"hook.") && key.ends_with(b".command"))
            || key.starts_with(b"filter.")
            || key.starts_with(b"include.")
            || key.starts_with(b"includeif.")
        {
            return Err(Error::conflict(
                "unsupported_git_config",
                "Checkout uses configured hook commands, custom filters or config includes",
            ));
        }
    }
    let top = checked(git(root).args(["rev-parse", "--show-toplevel"]), deadline)?;
    if top.strip_suffix(b"\n") != Some(root.as_os_str().as_bytes()) {
        return Err(unavailable());
    }
    Ok(true)
}

fn resolve(root: &Path, base: &str, deadline: Instant) -> Result<String> {
    let bad = || Error::invalid("Base must name an existing local commit or ref");
    if base.is_empty()
        || base.len() > 1024
        || base.starts_with('-')
        || base.contains("..")
        || !base
            .chars()
            .all(|c| c.is_alphanumeric() || "-_./".contains(c))
    {
        return Err(bad());
    }
    let rev = format!("{base}^{{commit}}");
    let out = checked(
        git(root).args(["rev-parse", "--verify", "--end-of-options", &rev]),
        deadline,
    )
    .map_err(|_| bad())?;
    let hash = std::str::from_utf8(&out).map_err(|_| bad())?.trim_end();
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    Ok(hash.to_owned())
}

pub(crate) fn head(root: &Path, deadline: Instant) -> Result<Option<String>> {
    if let Ok(hash) = resolve(root, "HEAD", deadline) {
        return Ok(Some(hash));
    }
    // Empty repositories have an unborn branch. A damaged or missing object
    // in an existing repository is an error, not a license to diff from zero.
    let branch = checked(
        git(root).args(["symbolic-ref", "--quiet", "HEAD"]),
        deadline,
    )?;
    let name = std::str::from_utf8(&branch)
        .map_err(|_| unavailable())?
        .trim_end();
    if !name.starts_with("refs/heads/") {
        return Err(unavailable());
    }
    let status = run(
        git(root).args(["show-ref", "--verify", "--quiet", "--", name]),
        0,
        deadline,
    )?
    .status;
    if status.code() != Some(1) {
        return Err(unavailable());
    }
    Ok(None)
}

/// Resolve the revision once. A concurrent branch update cannot change the
/// commit passed to worktree add. Never overwrite or remove an existing tree.
pub(crate) fn prepare(root: &Path, destination: &Path, base: &str) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let root = root.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Err(Error::invalid("New Worktree requires a Git root"));
    }
    let sha = resolve(&root, base, deadline)?;
    reserve_destination(&root, destination)?;
    let result = checked(
        git(&root)
            .args(["worktree", "add", "--quiet", "--detach", "--"])
            .arg(destination)
            .arg(&sha),
        deadline,
    );
    if result.is_err() {
        // Only the empty directory we just reserved can be removed here.
        let _ = fs::remove_dir(destination);
        return Err(Error::conflict(
            "worktree_failed",
            "Git could not prepare the worktree",
        ));
    }
    Ok(sha)
}

// Check the existing ancestor first, then check the parent again after
// creating missing directories. Reserve the final directory exclusively.
fn reserve_destination(root: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().ok_or_else(unavailable)?;
    if !destination.is_absolute()
        || destination.starts_with(root)
        || destination
            .components()
            .any(|c| c == Component::ParentDir || c.as_os_str() == ".git")
    {
        return Err(Error::invalid(
            "Choose an absolute worktree path outside the project",
        ));
    }
    let existing = parent
        .ancestors()
        .find(|dir| dir.exists())
        .ok_or_else(unavailable)?;
    require_outside(root, existing)?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|_| unavailable())?;
    require_outside(root, parent)?;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| {
            Error::conflict(
                "worktree_unavailable",
                "Worktree path already exists or is inaccessible",
            )
        })
}

fn require_outside(root: &Path, folder: &Path) -> Result<()> {
    if folder
        .canonicalize()
        .map_err(|_| unavailable())?
        .starts_with(root)
    {
        return Err(Error::invalid("Worktree destination is inside the project"));
    }
    Ok(())
}
