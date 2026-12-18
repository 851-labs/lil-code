//! Validate the Git administrative directory and reserve its HEAD and index.
//! Preserve any other metadata, including commits reachable only via a reflog.
use super::{Identity, changed, stale, unavailable};
use crate::{Error, Result, git::pointer, identity};
use rustix::fs::{AtFlags, Mode, OFlags, open, openat, statat, unlinkat};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

pub(super) fn verify(root: &Path, folder: &Path, base: &str) -> Result<Identity> {
    administration(root, folder, base, &[])
}

pub(super) fn reserve(
    root: &Path,
    folder: &Path,
    base: &str,
    expected: Identity,
) -> Result<[GitLock; 2]> {
    let admin = root
        .join(".git/worktrees")
        .join(folder.file_name().ok_or_else(unavailable)?);
    let locks = [
        GitLock::acquire(&admin, expected, "HEAD.lock")?,
        GitLock::acquire(&admin, expected, "index.lock")?,
    ];
    verify_reserved(root, folder, base, expected, &locks)?;
    Ok(locks)
}

pub(super) fn verify_reserved(
    root: &Path,
    folder: &Path,
    base: &str,
    expected: Identity,
    locks: &[GitLock; 2],
) -> Result<()> {
    if administration(root, folder, base, locks)? != expected {
        return Err(changed());
    }
    Ok(())
}

// Check both directions of the link before invoking Git, and keep Git's
// recursive cleanup confined to the canonical worktrees directory.
fn administration(root: &Path, folder: &Path, base: &str, locks: &[GitLock]) -> Result<Identity> {
    let common = root.join(".git");
    let admins = common.join("worktrees");
    if admins.canonicalize().ok().as_ref() != Some(&admins) {
        return Err(unavailable());
    }
    let link = folder.join(".git");
    let admin = pointer(&link, "gitdir: ")?;
    if admin.parent() != Some(admins.as_path())
        || admin.file_name() != folder.file_name()
        || pointer(&admin.join("gitdir"), "")? != link
        || pointer(&admin.join("commondir"), "")? != common
    {
        return Err(unavailable());
    }
    let id = identity(&admin)?;
    regular(&link)?;
    regular(&admin.join("index"))?;
    if read_metadata(&admin.join("HEAD"))?.trim_end() != base {
        return Err(changed());
    }
    for entry in fs::read_dir(&admin).map_err(|_| unavailable())? {
        let path = entry.map_err(|_| unavailable())?.path();
        match path.file_name().and_then(|v| v.to_str()) {
            Some("gitdir" | "commondir" | "HEAD" | "index") => regular(&path)?,
            Some("ORIG_HEAD") if read_metadata(&path)?.trim_end() == base => {}
            Some(name @ ("index.lock" | "HEAD.lock"))
                if locks.iter().any(|lock| lock.name == name && lock.owned()) => {}
            Some("refs" | "logs") => verify_history(&path, &admin.join("logs/HEAD"), base)?,
            _ => return Err(changed()),
        }
    }
    if !locks.iter().all(GitLock::owned) {
        return Err(stale());
    }
    Ok(id)
}

// A detached commit can be reachable from the reflog alone even after
// returning HEAD to the original base. Local refs must be empty.
fn verify_history(dir: &Path, head_log: &Path, base: &str) -> Result<()> {
    identity(dir)?;
    for entry in fs::read_dir(dir).map_err(|_| unavailable())? {
        let path = entry.map_err(|_| unavailable())?.path();
        if path != head_log {
            return Err(changed());
        }
        for line in read_metadata(&path)?.lines() {
            let mut fields = line.split(' ');
            let old = fields.next().ok_or_else(unavailable)?;
            let initial = old.len() == base.len() && old.bytes().all(|b| b == b'0');
            if fields.next() != Some(base) || (old != base && !initial) {
                return Err(changed());
            }
        }
    }
    Ok(())
}

fn regular(path: &Path) -> Result<()> {
    let m = path.symlink_metadata().map_err(|_| unavailable())?;
    if !m.is_file() || m.nlink() != 1 {
        return Err(unavailable());
    }
    Ok(())
}

fn read_metadata(path: &Path) -> Result<String> {
    const LIMIT: usize = 64 * 1024;
    regular(path)?;
    let mut value = String::new();
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .and_then(|f| f.take((LIMIT + 1) as u64).read_to_string(&mut value))
        .map_err(|_| unavailable())?;
    if value.len() > LIMIT {
        return Err(unavailable());
    }
    Ok(value)
}

pub(super) struct GitLock {
    dir: File,
    file: File,
    name: &'static str,
}

impl GitLock {
    fn acquire(path: &Path, id: Identity, name: &'static str) -> Result<Self> {
        let dir = File::from(
            open(
                path,
                OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(|_| unavailable())?,
        );
        let meta = dir.metadata().map_err(|_| unavailable())?;
        if (meta.dev(), meta.ino()) != id {
            return Err(stale());
        }
        let file = File::from(
            openat(
                &dir,
                name,
                OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| Error::Busy)?,
        );
        Ok(Self { dir, file, name })
    }

    fn owned(&self) -> bool {
        let Ok(meta) = self.file.metadata() else {
            return false;
        };
        meta.len() == 0
            && meta.nlink() == 1
            && statat(&self.dir, self.name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|s| s.st_ino == meta.ino())
    }
}

impl Drop for GitLock {
    fn drop(&mut self) {
        if self.owned() {
            let _ = unlinkat(&self.dir, self.name, AtFlags::empty());
        }
    }
}
