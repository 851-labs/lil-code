//! Save by exchanging two names in a held directory. Only remove the
//! displaced file after proving it is still the version the caller read.
use super::{
    Checkout, MAX_TEXT,
    access::{
        Target, ensure_named, io, revision, snapshot, stale, text_only, too_large, unavailable,
    },
};
use crate::{Error, Result};
use lil_code_protocol::FileSaved;
use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, openat, renameat_with, unlinkat};
use std::{
    fs::{File, Permissions},
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
};

fn recovery() -> Error {
    Error::FileRecovery
}

fn validate_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT {
        return Err(too_large());
    }
    if text.contains('\0') {
        return Err(text_only());
    }
    Ok(())
}

impl Checkout {
    /// Publish new text in an existing visible directory. A file, directory
    /// or link created since approval always wins. Never retry an uncertain save.
    pub fn create_file(&self, path: &str, text: &str) -> Result<FileSaved> {
        let target = Target::parse(path)?;
        validate_text(text)?;
        let dir = self.directory(target.folder)?;
        let mut staged = Staged::new(&dir)?;
        staged.file.write_all(text.as_bytes()).map_err(io)?;
        staged.file.sync_all().map_err(io)?;
        let version = revision(&staged.file.metadata().map_err(io)?, path, text);

        self.verify(target.folder, &dir)?;
        ensure_named(&dir, &staged.name, &staged.file)?;
        renameat_with(
            &dir,
            &staged.name,
            &dir,
            target.name,
            RenameFlags::NOREPLACE,
        )
        .map_err(|err| match err {
            rustix::io::Errno::EXIST => stale(),
            _ => unavailable(),
        })?;
        dir.sync_all().map_err(|_| Error::FileUncertain)?;
        if self.verify(target.folder, &dir).is_err()
            || ensure_named(&dir, target.name, &staged.file).is_err()
            || !snapshot(&staged.file, path, MAX_TEXT).is_ok_and(|f| f.version == version)
        {
            return Err(Error::FileUncertain);
        }
        Ok(FileSaved {
            path: path.into(),
            version,
        })
    }

    pub(super) fn replace(&self, path: &str, expected: &str, text: &str) -> Result<FileSaved> {
        let target = Target::parse(path)?;
        validate_text(text)?;
        let (dir, old) = target.open(self)?;
        old.try_lock().map_err(|_| Error::Busy)?;
        if snapshot(&old, path, MAX_TEXT)?.version != expected {
            return Err(stale());
        }
        let meta = old.metadata().map_err(io)?;
        self.verify(target.folder, &dir)?;
        let mut staged = Staged::new(&dir)?;
        let created = staged.file.metadata().map_err(io)?;
        if meta.uid() != created.uid()
            || meta.gid() != created.gid()
            || meta.mode() & 0o7200 != 0o200
        {
            return Err(Error::Forbidden);
        }
        staged.file.write_all(text.as_bytes()).map_err(io)?;
        staged
            .file
            .set_permissions(Permissions::from_mode(meta.mode() & 0o777))
            .map_err(io)?;
        staged.file.sync_all().map_err(io)?;
        let saved = revision(&staged.file.metadata().map_err(io)?, path, text);

        if snapshot(&old, path, MAX_TEXT)?.version != expected {
            return Err(stale());
        }
        self.verify(target.folder, &dir)?;
        self.publish(staged, &old, target, expected, saved)
    }

    fn publish(
        &self,
        staged: Staged<'_>,
        old: &File,
        target: Target<'_>,
        expected: &str,
        saved: String,
    ) -> Result<FileSaved> {
        let dir = staged.parent;
        let Target { path, folder, name } = target;
        // Never write or truncate an existing inode. Atomic exchange requires
        // both names to exist and preserves whatever was actually displaced.
        // Fail closed on filesystems without this primitive.
        ensure_named(dir, &staged.name, &staged.file)?;
        ensure_named(dir, name, old)?;
        staged.exchange(name)?;
        // From here on, only a verified rollback may release the request.
        // Flush the new name before removing the recovery copy.
        dir.sync_all().map_err(|_| Error::FileUncertain)?;
        let ours = || {
            snapshot(&staged.file, path, MAX_TEXT).is_ok_and(|f| f.version == saved)
                && ensure_named(dir, name, &staged.file).is_ok()
        };
        let verified = self.verify(folder, dir).is_ok()
            && ensure_named(dir, &staged.name, old).is_ok()
            && snapshot(old, path, MAX_TEXT).is_ok_and(|f| f.version == expected)
            && ours();
        if !verified {
            // Don't replace a subsequent writer's file. Leave the displaced
            // data intact if the exchange cannot safely be undone.
            if ours() && ensure_named(dir, &staged.name, old).is_ok() {
                staged.exchange(name).map_err(|_| recovery())?;
                ensure_named(dir, name, old).map_err(|_| recovery())?;
                dir.sync_all().map_err(|_| Error::FileUncertain)?;
                return Err(stale());
            }
            return Err(recovery());
        }
        ensure_named(dir, &staged.name, old).map_err(|_| recovery())?;
        unlinkat(dir, &staged.name, AtFlags::empty()).map_err(|_| Error::FileUncertain)?;
        dir.sync_all().map_err(|_| Error::FileUncertain)?;
        Ok(FileSaved {
            path: path.into(),
            version: saved,
        })
    }
}

struct Staged<'a> {
    parent: &'a File,
    name: String,
    file: File,
}

impl<'a> Staged<'a> {
    fn new(parent: &'a File) -> Result<Self> {
        let name = format!(".lil-code-{}", uuid::Uuid::new_v4());
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = openat(parent, &name, flags, Mode::RUSR | Mode::WUSR).map_err(io)?;
        Ok(Self {
            parent,
            name,
            file: file.into(),
        })
    }

    fn exchange(&self, name: &str) -> Result<()> {
        renameat_with(
            self.parent,
            &self.name,
            self.parent,
            name,
            RenameFlags::EXCHANGE,
        )
        .map_err(|_| unavailable())
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        // Clean up only our own temporary file. A failed exchange or another
        // writer may have left unrelated data under this name.
        if ensure_named(self.parent, &self.name, &self.file).is_ok() {
            let _ = unlinkat(self.parent, &self.name, AtFlags::empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};
    use tempfile::tempdir;

    #[test]
    fn replacement_in_the_last_check_to_exchange_window_is_preserved() {
        for replacement in [
            "edit",
            "new-inode",
            "hardlink",
            "symlink",
            "moved-directory",
        ] {
            let scratch = tempdir().unwrap();
            let outside = scratch.path().join("outside");
            fs::write(&outside, "outside").unwrap();
            let work = scratch.path().join("work");
            let folder = work.join("src");
            fs::create_dir_all(&folder).unwrap();
            let target = folder.join("file");
            fs::write(&target, "original").unwrap();

            let checkout = Checkout::fixture(work);
            let path = "src/file";
            let checked = Target::parse(path).unwrap();
            let (dir, old) = checked.open(&checkout).unwrap();
            let expected = snapshot(&old, path, MAX_TEXT).unwrap().version;
            let mut staged = Staged::new(&dir).unwrap();
            staged.file.write_all(b"ours").unwrap();
            let saved = snapshot(&staged.file, path, MAX_TEXT).unwrap().version;

            // Interleave a specific external action after validating both
            // descriptors and immediately before the exchange syscall.
            let moved = scratch.path().join("moved");
            match replacement {
                "edit" => fs::write(&target, "external").unwrap(),
                "new-inode" => {
                    fs::remove_file(&target).unwrap();
                    fs::write(&target, "external").unwrap();
                }
                "hardlink" => {
                    fs::remove_file(&target).unwrap();
                    fs::hard_link(&outside, &target).unwrap();
                }
                "symlink" => {
                    fs::remove_file(&target).unwrap();
                    symlink(&outside, &target).unwrap();
                }
                _ => {
                    fs::rename(&folder, &moved).unwrap();
                    symlink(scratch.path(), &folder).unwrap();
                }
            }
            assert!(
                checkout
                    .publish(staged, &old, checked, &expected, saved)
                    .is_err()
            );
            match replacement {
                "edit" | "new-inode" => {
                    assert_eq!(fs::read_to_string(&target).unwrap(), "external")
                }
                "hardlink" => assert_eq!(fs::metadata(&outside).unwrap().nlink(), 2),
                "symlink" => assert_eq!(fs::read_link(&target).unwrap(), outside),
                _ => assert_eq!(fs::read_to_string(moved.join("file")).unwrap(), "original"),
            }
            assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
            let actual = if moved.exists() { moved } else { folder };
            assert_eq!(fs::read_dir(actual).unwrap().count(), 1);
        }
    }
}
