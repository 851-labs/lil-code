//! Descriptor-relative reads and writes of a single reviewed file.
//! Keep the parent directory open from validation through the final rename.
mod apply;

use super::MAX_FILE;
use crate::{
    error::Result,
    projects::restore::{Identity, digest, plain_metadata, stale, unsupported},
};
use rustix::{
    fs::{self, AtFlags, Mode, OFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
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
    let named = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(|_| stale())?;
    if named.st_dev != stat.st_dev
        || named.st_ino != m.ino()
        || named.st_nlink != 1
        || !fs::FileType::from_raw_mode(named.st_mode).is_file()
        || Mark::from_bytes(&f.metadata().map_err(|_| stale())?, &text) != mark
    {
        return Err(stale());
    }
    Ok(Image {
        mark: Some(mark),
        text,
    })
}
