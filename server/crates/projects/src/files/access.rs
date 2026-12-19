//! Access a registered checkout through no-follow directory descriptors.
//! Names are checked before opening. Recheck the name and directory against
//! the held descriptors before returning bytes or publishing a replacement.
use super::Checkout;
use crate::{Error, Result};
use lil_code_protocol::FileText;
use rustix::fs::{AtFlags, CWD, FileType, Mode, OFlags, Stat, fstat, openat, statat};
use std::{
    fs::{File, Metadata},
    os::unix::fs::{FileExt, MetadataExt},
};

const MAX_DEPTH: usize = 16;
const MAX_PATH: usize = 1024;

fn invalid_path() -> Error {
    Error::Invalid("Choose a visible relative path inside this checkout")
}

pub(super) fn stale() -> Error {
    Error::FileChanged
}

pub(super) fn unavailable() -> Error {
    Error::FileUnavailable
}

pub(super) fn io(e: impl Into<std::io::Error>) -> Error {
    match e.into().kind() {
        std::io::ErrorKind::NotFound => Error::Missing,
        std::io::ErrorKind::PermissionDenied => Error::Forbidden,
        _ => unavailable(),
    }
}

pub(super) fn too_large() -> Error {
    Error::Invalid("Text files must fit within 256 KiB")
}

pub(super) fn text_only() -> Error {
    Error::Invalid("Expected UTF-8 text without NUL bytes")
}

// File browsing is limited to visible entries. Git and reviews also support
// non-sensitive project dotfiles such as .gitignore.
pub(super) fn visible(name: &str) -> bool {
    name.trim() == name
        && !name.contains(':')
        && !name.chars().any(char::is_control)
        && name.chars().find(|c| c.is_ascii() || c.is_alphanumeric()) != Some('.')
        && !crate::protection::sensitive(name)
}

pub(super) fn within_bounds(path: &str) -> bool {
    path.len() <= MAX_PATH && path.split('/').count() <= MAX_DEPTH
}

fn validate(path: &str) -> Result<()> {
    if !within_bounds(path) || !path.split('/').all(visible) {
        return Err(invalid_path());
    }
    Ok(())
}

/// Only an omitted directory selects the checkout root. An explicit empty
/// component is invalid, including at the start or end of a path.
pub(super) fn directory_path(path: Option<String>) -> Result<String> {
    if let Some(p) = &path {
        validate(p)?;
    }
    Ok(path.unwrap_or_default())
}

/// Keep the validated path, parent and basename together. The full
/// relative path identifies the version, while openat receives one name.
pub(super) struct Target<'a> {
    pub(super) path: &'a str,
    pub(super) folder: &'a str,
    pub(super) name: &'a str,
}

impl<'a> Target<'a> {
    pub(super) fn parse(path: &'a str) -> Result<Self> {
        validate(path)?;
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        Ok(Self { path, folder, name })
    }

    pub(super) fn open(&self, checkout: &Checkout) -> Result<(File, File)> {
        let dir = checkout.directory(self.folder)?;
        let file = child(&dir, self.name, FileType::RegularFile)?;
        Ok((dir, file))
    }
}

fn read_flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY
}

fn same_inode(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}

pub(super) fn entry(parent: &File, name: &str) -> Result<Stat> {
    let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;
    if stat.st_dev != fstat(parent).map_err(io)?.st_dev {
        return Err(Error::Forbidden);
    }
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::Directory => Ok(stat),
        FileType::RegularFile if stat.st_nlink == 1 => Ok(stat),
        _ => Err(Error::Forbidden),
    }
}

fn child(parent: &File, name: &str, expected: FileType) -> Result<File> {
    let stat = entry(parent, name)?;
    if FileType::from_raw_mode(stat.st_mode) != expected {
        return Err(invalid_path());
    }
    let directory = expected == FileType::Directory;
    let flags = if directory {
        read_flags() | OFlags::DIRECTORY
    } else {
        read_flags()
    };
    let file = File::from(openat(parent, name, flags, Mode::empty()).map_err(io)?);
    let opened = fstat(&file).map_err(io)?;
    if !same_inode(&stat, &opened) || (!directory && opened.st_nlink != 1) {
        return Err(stale());
    }
    Ok(file)
}

pub(super) fn ensure_named(parent: &File, name: &str, file: &File) -> Result<()> {
    if !same_inode(&entry(parent, name)?, &fstat(file).map_err(io)?) {
        return Err(stale());
    }
    Ok(())
}

impl Checkout {
    // Input is a validated directory path, a parent from Target or a child
    // returned by list. Open one component at a time without following links.
    pub(super) fn directory(&self, path: &str) -> Result<File> {
        let mut dir = File::from(
            openat(
                CWD,
                &self.path,
                read_flags() | OFlags::DIRECTORY,
                Mode::empty(),
            )
            .map_err(|_| unavailable())?,
        );
        let m = dir.metadata().map_err(io)?;
        if (m.dev(), m.ino()) != self.identity {
            return Err(unavailable());
        }
        if !path.is_empty() {
            for name in path.split('/') {
                dir = child(&dir, name, FileType::Directory)?;
            }
        }
        Ok(dir)
    }

    pub(super) fn verify(&self, path: &str, dir: &File) -> Result<()> {
        let current = self.directory(path)?;
        if !same_inode(&fstat(&current).map_err(io)?, &fstat(dir).map_err(io)?) {
            return Err(stale());
        }
        Ok(())
    }
}

/// Read from an already opened file. Reject size, timestamp or link count
/// changes observed during the read, even when the byte count is unchanged.
pub(super) fn bytes(file: &File, max: usize) -> Result<(Metadata, Vec<u8>)> {
    let before = file.metadata().map_err(io)?;
    if !before.is_file() || before.nlink() != 1 {
        return Err(Error::Forbidden);
    }
    if before.len() > max as u64 {
        return Err(too_large());
    }
    let mut bytes = vec![0; before.len() as usize];
    file.read_exact_at(&mut bytes, 0).map_err(|_| stale())?;
    let after = file.metadata().map_err(io)?;
    if before.len() != after.len()
        || after.nlink() != 1
        || before.mtime() != after.mtime()
        || before.mtime_nsec() != after.mtime_nsec()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err(stale());
    }
    Ok((before, bytes))
}

pub(super) fn snapshot(file: &File, path: &str, max: usize) -> Result<FileText> {
    let (before, bytes) = bytes(file, max)?;
    if bytes.contains(&0) {
        return Err(text_only());
    }
    let text = String::from_utf8(bytes).map_err(|_| text_only())?;
    Ok(FileText {
        path: path.into(),
        version: revision(&before, path, &text),
        text,
    })
}

pub(super) fn revision(m: &Metadata, path: &str, text: &str) -> String {
    // Rename changes ctime. Include the inode, permissions, mtime and text so
    // an atomic replacement or a same-length edit can invalidate old reads.
    let mut hash = blake3::Hasher::new();
    hash.update(&m.dev().to_le_bytes())
        .update(&m.ino().to_le_bytes())
        .update(&m.mode().to_le_bytes())
        .update(&m.mtime().to_le_bytes())
        .update(&m.mtime_nsec().to_le_bytes())
        .update(path.as_bytes())
        .update(&[0])
        .update(text.as_bytes());
    hash.finalize().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_omitted_directory_selects_root() {
        assert_eq!(directory_path(None).unwrap(), "");
        for path in [
            "",
            "/",
            "/file",
            "src/",
            "src//file",
            "../file",
            ".gitignore",
            "src/.hidden",
        ] {
            assert!(directory_path(Some(path.to_owned())).is_err(), "{path}");
            assert!(Target::parse(path).is_err(), "{path}");
        }
    }

    #[test]
    fn path_limits_apply_to_the_whole_relative_name() {
        let deep = ["part"; MAX_DEPTH].join("/");
        let long = format!("{}/x", vec!["a".repeat(255); 4].join("/"));
        assert_eq!(long.len(), MAX_PATH + 1);
        assert!(Target::parse(&deep).is_ok());
        assert!(Target::parse(&format!("{deep}/file")).is_err());
        assert!(Target::parse(&long[1..]).is_ok());
        assert!(Target::parse(&long).is_err());
    }
}
