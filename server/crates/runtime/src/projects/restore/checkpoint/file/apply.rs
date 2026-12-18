//! Publish the reviewed bytes atomically, keeping the displaced file until
//! the directory entry and both sides of the swap have been verified.
use super::{MAX_FILE, Mark, Target, identity, image};
use crate::{
    error::{Error, Result},
    projects::restore::{checkpoint::Entry, plain_metadata, stale, unsupported},
    uid,
};
use rustix::{
    fs::{self, AtFlags, Mode, OFlags, RenameFlags},
    io::Errno,
};
use std::{
    fs::{File, Permissions},
    io::{Seek, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

fn retained() -> Error {
    Error::conflict(
        "restore_conflict",
        "Check the file and any retained .lil-restore copy before continuing",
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
    let f = File::from(
        fs::openat(
            dir,
            temp,
            OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::RUSR | Mode::WUSR,
        )
        .map_err(|_| unsupported())?,
    );
    write_stage(f, dir, temp, before, text)
}

fn write_stage(mut f: File, dir: &File, temp: &str, before: &Mark, text: &str) -> Result<Mark> {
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
        // A failing write may have produced only a prefix. Another writer
        // can also have changed the bytes without replacing this inode.
        let written = f
            .stream_position()
            .ok()
            .and_then(|pos| usize::try_from(pos).ok())
            .and_then(|len| text.get(..len))
            .ok_or_else(retained)?;
        discard(dir, temp, &Mark::from_bytes(&m, written))?;
        return Err(unsupported());
    }
    Ok(mark)
}

fn discard(dir: &File, name: &str, expected: &Mark) -> Result<()> {
    if !moved_matches(dir, name, expected) {
        return Err(retained());
    }
    fs::unlinkat(dir, name, AtFlags::empty()).map_err(|_| retained())
}

impl Target {
    pub(in crate::projects::restore::checkpoint) fn apply(
        self,
        root: &Path,
        path: &str,
        entry: &Entry,
        restored: &str,
    ) -> Result<()> {
        self.prepare(root, path, entry, restored)?.commit()
    }

    fn prepare<'a>(
        &'a self,
        root: &'a Path,
        path: &'a str,
        entry: &'a Entry,
        restored: &str,
    ) -> Result<Pending<'a>> {
        let temp = format!(".lil-restore-{}", uid());
        let staged = entry
            .before
            .as_ref()
            .map(|before| stage(&self.dir, &temp, before, restored))
            .transpose()?;
        let pending = Pending {
            target: self,
            temp,
            staged,
            displaced: None,
            root,
            path,
            entry,
        };
        // Recheck the directory and postimage after writing the temporary file.
        if !pending.same_parent() || !self.read(MAX_FILE).is_ok_and(|im| im.mark == entry.after) {
            pending.clean_stage()?;
            return Err(stale());
        }
        Ok(pending)
    }
}

// The hidden name holds our staged bytes before publication and the
// displaced file afterwards. Never unconditionally remove it on drop.
struct Pending<'a> {
    target: &'a Target,
    temp: String,
    staged: Option<Mark>,
    displaced: Option<fs::Stat>,
    root: &'a Path,
    path: &'a str,
    entry: &'a Entry,
}

impl Pending<'_> {
    fn commit(self) -> Result<()> {
        self.publish()?.finish()
    }

    fn same_parent(&self) -> bool {
        Target::open(self.root, self.path)
            .and_then(|current| identity(&current.dir))
            .is_ok_and(|id| id == self.entry.parent)
    }

    fn clean_stage(&self) -> Result<()> {
        if let Some(mark) = &self.staged {
            discard(&self.target.dir, &self.temp, mark)?;
        }
        Ok(())
    }

    fn publish(self) -> Result<Self> {
        let moved = self.exchange()?;
        moved.check_backup()?;
        Ok(moved)
    }

    fn exchange(mut self) -> Result<Self> {
        let dir = &self.target.dir;
        let name = self.target.name.as_str();
        let temp = self.temp.as_str();
        if let Some(mark) = &self.staged
            && !image(dir, temp, MAX_FILE).is_ok_and(|im| im.mark.as_ref() == Some(mark))
        {
            return Err(retained());
        }
        // Identify the live file before renaming. A substitute at the
        // hidden name must never become its own proof of identity.
        if self.entry.after.is_some() {
            let Ok(current) = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) else {
                self.clean_stage()?;
                return Err(stale());
            };
            if current.st_nlink != 1 || !fs::FileType::from_raw_mode(current.st_mode).is_file() {
                self.clean_stage()?;
                return Err(stale());
            }
            self.displaced = Some(current);
        }
        // Atomic no-clobber for a deleted path. Otherwise move the file we
        // displaced aside until we know it is still exactly the reviewed one.
        let result = match (&self.staged, &self.entry.after) {
            (_, None) => fs::renameat_with(dir, temp, dir, name, RenameFlags::NOREPLACE),
            (None, _) => fs::renameat_with(dir, name, dir, temp, RenameFlags::NOREPLACE),
            _ => fs::renameat_with(dir, temp, dir, name, RenameFlags::EXCHANGE),
        };
        if result.is_err() {
            self.clean_stage()?;
            return Err(stale());
        }
        Ok(self)
    }

    fn backup_metadata(&self) -> Result<fs::Stat> {
        fs::statat(
            &self.target.dir,
            self.temp.as_str(),
            AtFlags::SYMLINK_NOFOLLOW,
        )
        .map_err(|_| retained())
    }

    fn check_live(&self) -> Result<()> {
        // Undoing an addition should leave the name absent. A recreated
        // file belongs to the following writer, even if its bytes match.
        let ours = match &self.staged {
            Some(mark) => moved_matches(&self.target.dir, &self.target.name, mark),
            None => matches!(
                fs::statat(
                    &self.target.dir,
                    self.target.name.as_str(),
                    AtFlags::SYMLINK_NOFOLLOW
                ),
                Err(Errno::NOENT)
            ),
        };
        if ours {
            Ok(())
        } else if self.entry.after.is_some() {
            Err(retained())
        } else {
            Err(stale())
        }
    }

    fn check_backup(&self) -> Result<()> {
        // A writer with the displaced file still open can legitimately
        // change its contents. Never substitute a different recovery file.
        if let Some(previous) = &self.displaced {
            let now = self.backup_metadata()?;
            if previous.st_dev != now.st_dev
                || previous.st_ino != now.st_ino
                || fs::FileType::from_raw_mode(previous.st_mode)
                    != fs::FileType::from_raw_mode(now.st_mode)
            {
                return Err(retained());
            }
        }
        Ok(())
    }

    fn rollback(&self) -> Result<()> {
        self.check_backup()?;
        // A second save may have landed while we examined the displaced file.
        self.check_live()?;
        let dir = &self.target.dir;
        let name = self.target.name.as_str();
        let temp = self.temp.as_str();
        match (&self.staged, &self.entry.after) {
            (_, None) => fs::renameat_with(dir, name, dir, temp, RenameFlags::NOREPLACE),
            (None, _) => fs::renameat_with(dir, temp, dir, name, RenameFlags::NOREPLACE),
            _ => fs::renameat_with(dir, temp, dir, name, RenameFlags::EXCHANGE),
        }
        .map_err(|_| retained())?;
        self.clean_stage()?;
        dir.sync_all().map_err(|_| Error::internal())
    }

    fn finish(self) -> Result<()> {
        let dir = &self.target.dir;
        // Make the swap durable before discarding any recovery copy.
        if dir.sync_all().is_err() {
            self.rollback()?;
            return Err(Error::internal());
        }
        if !self.same_parent()
            || self
                .entry
                .after
                .as_ref()
                .is_some_and(|expected| !moved_matches(dir, &self.temp, expected))
        {
            self.rollback()?;
            return Err(stale());
        }
        self.check_live()?;
        if let Some(expected) = &self.entry.after {
            discard(dir, &self.temp, expected)?;
            dir.sync_all().map_err(|_| Error::internal())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
