//! Verify Git paths without following aliases. A deleted path is valid in
//! a diff. Bind every existing ancestor to the snapshot used for that diff.
use super::sensitive;
use crate::{Error, Result};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, Stat, fstat, open, openat, readlinkat, statat};
use rustix::io::Errno;
use std::{fs::File, io::Read, path::Path};
use zeroize::Zeroizing;

fn refused() -> Error {
    Error::conflict("protected_file", "Review protected paths locally")
}

fn same_snapshot(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_mode == b.st_mode
        && a.st_size == b.st_size
        && a.st_nlink == b.st_nlink
        && a.st_ctime == b.st_ctime
        && a.st_ctime_nsec == b.st_ctime_nsec
}

/// The directory entry, opened descriptor and final recheck must agree.
fn verify_opened(file: &File, expected: &Stat) -> Result<()> {
    let opened = fstat(file).map_err(|_| refused())?;
    if !same_snapshot(expected, &opened) {
        return Err(refused());
    }
    Ok(())
}

/// Keep the parent descriptor and metadata for each existing directory.
/// A final symlink is always treated as link text and never followed.
pub(crate) struct Checked<'a> {
    root: &'a Path,
    path: &'a str,
    parent: File,
    directories: Vec<Stat>,
    stat: Option<Stat>,
}

const READ: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY);

impl<'a> Checked<'a> {
    pub(crate) fn new(root: &'a Path, path: &'a str) -> Result<Self> {
        if sensitive(path) {
            return Err(refused());
        }
        let flags = READ | OFlags::DIRECTORY;
        let mut parent = File::from(open(root, flags, Mode::empty()).map_err(|_| refused())?);
        let root_stat = fstat(&parent).map_err(|_| refused())?;
        let device = root_stat.st_dev;
        let mut directories = vec![root_stat];
        let mut parts = path.split('/').peekable();
        let mut stat = None;
        while let Some(part) = parts.next() {
            let current = match statat(&parent, part, AtFlags::SYMLINK_NOFOLLOW) {
                // A missing parent represents the same deletion as a missing leaf.
                Err(Errno::NOENT) => break,
                Ok(s) if s.st_dev == device => s,
                _ => return Err(refused()),
            };
            let kind = FileType::from_raw_mode(current.st_mode);
            if parts.peek().is_some() {
                if kind != FileType::Directory {
                    return Err(refused());
                }
                parent =
                    File::from(openat(&parent, part, flags, Mode::empty()).map_err(|_| refused())?);
                verify_opened(&parent, &current)?;
                directories.push(current);
            } else if matches!(kind, FileType::RegularFile | FileType::Symlink)
                && current.st_nlink == 1
            {
                stat = Some(current);
            } else {
                return Err(refused());
            }
        }
        Ok(Self {
            root,
            path,
            parent,
            directories,
            stat,
        })
    }

    pub(crate) fn recheck(&self) -> Result<()> {
        let now = Self::new(self.root, self.path)?;
        // Replacing and restoring a parent can leave the final inode intact.
        // Check directory change times as well before releasing a Git diff.
        if self.directories.len() != now.directories.len()
            || self
                .directories
                .iter()
                .zip(&now.directories)
                .any(|(a, b)| !same_snapshot(a, b))
        {
            return Err(refused());
        }
        match (&self.stat, &now.stat) {
            (None, None) => Ok(()),
            (Some(a), Some(b)) if same_snapshot(a, b) => Ok(()),
            _ => Err(refused()),
        }
    }

    pub(crate) fn length(&self) -> u64 {
        self.stat.as_ref().map_or(0, |s| s.st_size as u64)
    }

    /// Snapshot the exact bytes through a no-follow descriptor. Staging passes
    /// these bytes to Git over stdin instead of letting it reopen a mutable path.
    pub(crate) fn read(&self, limit: u64) -> Result<Option<Contents>> {
        let Some(stat) = &self.stat else {
            return Ok(None);
        };
        let length = self.length();
        if length > limit {
            return Err(refused());
        }
        let name = self.path.rsplit('/').next().ok_or_else(refused)?;
        let mut bytes = Zeroizing::new(Vec::new());
        let mode = if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
            let link = readlinkat(&self.parent, name, Vec::new()).map_err(|_| refused())?;
            bytes.extend_from_slice(link.to_bytes());
            "120000"
        } else {
            let file =
                File::from(openat(&self.parent, name, READ, Mode::empty()).map_err(|_| refused())?);
            verify_opened(&file, stat)?;
            (&file)
                .take(length + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| refused())?;
            verify_opened(&file, stat)?;
            if stat.st_mode & 0o100 != 0 {
                "100755"
            } else {
                "100644"
            }
        };
        if bytes.len() as u64 != length {
            return Err(refused());
        }
        self.recheck()?;
        Ok(Some(Contents { mode, bytes }))
    }
}

pub(crate) struct Contents {
    pub(crate) mode: &'static str,
    pub(crate) bytes: Zeroizing<Vec<u8>>,
}

#[cfg(test)]
mod tests {
    use super::Checked;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn changed_aliases_are_rejected_before_read_and_after_diff() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = root.join("source");
        let sibling = root.join("alias");
        fs::write(&path, "safe").unwrap();
        let before = Checked::new(root, "source").unwrap();
        fs::hard_link(&path, &sibling).unwrap();
        assert!(before.read(100).is_err());
        assert!(before.recheck().is_err());
        assert!(Checked::new(root, "source").is_err());
        fs::remove_file(&sibling).unwrap();
        let before = Checked::new(root, "source").unwrap();
        fs::rename(&path, &sibling).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(before.read(100).is_err());
        assert!(before.recheck().is_err());
    }

    #[test]
    fn review_reads_link_text_without_following_directory_aliases() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/readme"), "contents").unwrap();
        symlink("src", root.join("alias")).unwrap();
        assert!(Checked::new(root, "alias/readme").is_err());
        let link = Checked::new(root, "alias").unwrap();
        assert!(link.read(2).is_err());
        let data = link.read(3).unwrap().unwrap();
        assert_eq!(data.mode, "120000");
        assert_eq!(data.bytes.as_slice(), b"src");
    }

    #[test]
    fn deletion_with_missing_parent_is_rechecked_before_review() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let removed = Checked::new(root, "src/readme").unwrap();
        assert!(removed.read(1).unwrap().is_none());
        removed.recheck().unwrap();
        fs::create_dir(root.join("src")).unwrap();
        assert!(removed.recheck().is_err());
    }
}
