//! Descriptor-relative reads and writes of a single reviewed file.
//! Keep the parent directory open from validation through the final rename.
use super::{Entry, MAX_FILE};
use crate::{
    error::{Error, Result},
    projects::restore::{Identity, digest, plain_metadata, stale, unsupported},
    uid,
};
use rustix::{
    fs::{self, AtFlags, Mode, OFlags, RenameFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, Permissions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path},
};
use zeroize::Zeroizing;

fn namesafe(name: &str) -> bool {
    !name.starts_with('.')
        && !name.chars().any(char::is_control)
        && !crate::projects::protection::sensitive(name)
}

fn directory_flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW
}

pub(super) fn open_root(root: &Path) -> Result<File> {
    Ok(File::from(
        fs::open(root, directory_flags(), Mode::empty()).map_err(|_| stale())?,
    ))
}

pub(super) fn identity(dir: &File) -> Result<Identity> {
    let m = dir.metadata().map_err(|_| stale())?;
    Ok((m.dev(), m.ino()))
}

pub(super) struct Target {
    pub(super) dir: File,
    pub(super) name: String,
}

impl Target {
    pub(super) fn open(root: &Path, path: &str) -> Result<Self> {
        if path.len() > 4096 || path.split('/').count() > 64 || !path.split('/').all(namesafe) {
            return Err(unsupported());
        }
        let path = Path::new(path);
        let mut dir = open_root(root)?;
        for c in path.parent().ok_or_else(unsupported)?.components() {
            let Component::Normal(name) = c else {
                return Err(unsupported());
            };
            dir = File::from(
                fs::openat(&dir, name, directory_flags(), Mode::empty()).map_err(|_| stale())?,
            );
            if !matches!(
                fs::statat(&dir, ".git", AtFlags::SYMLINK_NOFOLLOW),
                Err(Errno::NOENT)
            ) {
                return Err(unsupported());
            }
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(unsupported)?;
        Ok(Self {
            dir,
            name: name.to_string(),
        })
    }

    pub(super) fn read(&self, limit: usize) -> Result<Image> {
        image(&self.dir, &self.name, limit)
    }
}

#[derive(Serialize, Deserialize, PartialEq)]
pub(super) struct Mark {
    pub(super) hash: String,
    mode: u32,
    inode: Identity,
    group: u32,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Mark {
    fn from_bytes(m: &std::fs::Metadata, bytes: &str) -> Self {
        Self {
            hash: digest(bytes),
            mode: m.mode() & 0o777,
            inode: (m.dev(), m.ino()),
            group: m.gid(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        }
    }
}

pub(super) struct Image {
    pub(super) mark: Option<Mark>,
    pub(super) text: Zeroizing<String>,
}

fn image(dir: &File, name: &str, limit: usize) -> Result<Image> {
    let mut text = Zeroizing::new(String::new());
    let stat = match fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Err(Errno::NOENT) => return Ok(Image { mark: None, text }),
        Err(_) => return Err(stale()),
        Ok(st) => st,
    };
    if !fs::FileType::from_raw_mode(stat.st_mode).is_file() {
        return Err(unsupported());
    }
    let f = File::from(
        fs::openat(
            dir,
            name,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY,
            Mode::empty(),
        )
        .map_err(|_| stale())?,
    );
    let m = f.metadata().map_err(|_| stale())?;
    if !m.is_file()
        || m.nlink() != 1
        || m.mode() & 0o7000 != 0
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.len() > limit.min(MAX_FILE) as u64
        || !plain_metadata(&f)
    {
        return Err(unsupported());
    }
    (&f).take(m.len() + 1)
        .read_to_string(&mut text)
        .map_err(|_| unsupported())?;
    if text.len() as u64 != m.len() || text.contains('\0') {
        return Err(unsupported());
    }
    let mark = Mark::from_bytes(&m, &text);
    if Mark::from_bytes(&f.metadata().map_err(|_| stale())?, &text) != mark {
        return Err(stale());
    }
    Ok(Image {
        mark: Some(mark),
        text,
    })
}

fn retained() -> Error {
    Error::conflict(
        "restore_conflict",
        "Inspect the retained .lil-restore file before continuing",
    )
}

fn moved_matches(dir: &File, name: &str, expected: &Mark) -> bool {
    image(dir, name, MAX_FILE).is_ok_and(|im| {
        im.mark.is_some_and(|mut actual| {
            // Renaming changes ctime, even for an unchanged inode.
            actual.changed = expected.changed;
            actual == *expected
        })
    })
}

fn stage(dir: &File, temp: &str, before: &Mark, text: &str) -> Result<Mark> {
    let mut f = File::from(
        fs::openat(
            dir,
            temp,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| unsupported())?,
    );
    let done = f
        .write_all(text.as_bytes())
        .and_then(|_| f.set_permissions(Permissions::from_mode(before.mode)))
        .and_then(|_| f.sync_all());
    let m = f.metadata().map_err(|_| retained())?;
    let mark = Mark::from_bytes(&m, text);
    if done.is_err()
        || !plain_metadata(&f)
        || mark.group != before.group
        || mark.mode != before.mode
    {
        if fs::statat(dir, temp, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|s| s.st_ino == m.ino()) {
            fs::unlinkat(dir, temp, AtFlags::empty()).map_err(|_| retained())?;
        }
        return Err(unsupported());
    }
    Ok(mark)
}

impl Target {
    pub(super) fn apply(
        self,
        root: &Path,
        path: &str,
        entry: &Entry,
        restored: &str,
    ) -> Result<()> {
        let dir = &self.dir;
        let name = self.name.as_str();
        let temp = format!(".lil-restore-{}", uid());
        let temp = temp.as_str();
        let after = &entry.after;
        let staged = entry
            .before
            .as_ref()
            .map(|before| stage(dir, temp, before, restored))
            .transpose()?;
        let clean_stage = || -> Result<()> {
            if let Some(mark) = &staged {
                if !moved_matches(dir, temp, mark) {
                    return Err(retained());
                }
                fs::unlinkat(dir, temp, AtFlags::empty()).map_err(|_| retained())?;
            }
            Ok(())
        };
        // Recheck directory and postimage after writing the temporary file.
        if !Self::open(root, path)
            .and_then(|current| identity(&current.dir))
            .is_ok_and(|id| id == entry.parent)
            || !self.read(MAX_FILE).is_ok_and(|im| im.mark == *after)
        {
            clean_stage()?;
            return Err(stale());
        }
        // Atomic no-clobber for a deleted path. Otherwise move the file we
        // displaced aside until we know it is still exactly the reviewed one.
        let result = match (&staged, after) {
            (_, None) => fs::renameat_with(dir, temp, dir, name, RenameFlags::NOREPLACE),
            (None, _) => fs::renameat_with(dir, name, dir, temp, RenameFlags::NOREPLACE),
            _ => fs::renameat_with(dir, temp, dir, name, RenameFlags::EXCHANGE),
        };
        if result.is_err() {
            clean_stage()?;
            return Err(stale());
        }
        if let Some(mark) = &staged
            && !moved_matches(dir, name, mark)
        {
            // A competing writer has taken over. Keep both files.
            return Err(retained());
        }
        if let Some(expected) = after {
            if !moved_matches(dir, temp, expected) {
                let flags = if staged.is_none() {
                    RenameFlags::NOREPLACE
                } else {
                    RenameFlags::EXCHANGE
                };
                fs::renameat_with(dir, temp, dir, name, flags).map_err(|_| retained())?;
                clean_stage()?;
                return Err(stale());
            }
            fs::unlinkat(dir, temp, AtFlags::empty()).map_err(|_| retained())?;
        }
        dir.sync_all().map_err(|_| Error::internal())?;
        Ok(())
    }
}
