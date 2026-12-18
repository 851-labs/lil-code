//! Local file access. Resolve the registered checkout identity, then work from
//! directory descriptors. Never join a client path onto a host path and open it.
use crate::{Change, Error, Result, api::Call};
use lil_code_protocol::*;
use rustix::fs::{
    AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, Stat, fstat, openat, renameat_with,
    statat, unlinkat,
};
use std::{
    fs::{File, Metadata, Permissions},
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::PathBuf,
};

const MAX_TEXT: usize = 256 * 1024;
const MAX_SEARCH: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;
const MAX_DEPTH: usize = 16;
const MAX_PATH: usize = 1024;

fn invalid_path() -> Error {
    Error::invalid("Choose a visible relative path inside this checkout")
}
fn stale() -> Error {
    Error::conflict("file_changed", "Read the file again before saving")
}
fn unavailable() -> Error {
    Error::conflict("file_unavailable", "Cannot access this file safely")
}
fn io(e: impl Into<std::io::Error>) -> Error {
    match e.into().kind() {
        std::io::ErrorKind::NotFound => Error::missing(),
        std::io::ErrorKind::PermissionDenied => Error::forbidden(),
        _ => unavailable(),
    }
}
fn too_large() -> Error {
    Error::invalid("Text files must fit within 256 KiB")
}
fn text_only() -> Error {
    Error::invalid("Expected UTF-8 text without NUL bytes")
}

// File browsing is limited to visible entries. Git and reviews also support
// non-sensitive project dotfiles such as .gitignore.
fn visible(name: &str) -> bool {
    name.trim() == name
        && !name.contains(':')
        && !name.chars().any(char::is_control)
        && name.chars().find(|c| c.is_ascii() || c.is_alphanumeric()) != Some('.')
        && !crate::protection::sensitive(name)
}
fn validate(path: &str) -> Result<()> {
    if path.len() > MAX_PATH || path.split('/').count() > MAX_DEPTH || !path.split('/').all(visible)
    {
        return Err(invalid_path());
    }
    Ok(())
}
fn directory_path(path: Option<String>) -> Result<String> {
    if let Some(p) = &path {
        validate(p)?;
    }
    Ok(path.unwrap_or_default())
}
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}
fn limit(value: Option<usize>, default: usize, max: usize) -> Result<usize> {
    Some(value.unwrap_or(default))
        .filter(|n| (1..=max).contains(n))
        .ok_or(Error::invalid("Limit outside the supported range"))
}

struct Checkout {
    path: PathBuf,
    identity: (u64, u64),
}

impl Call<'_> {
    fn files(&self, project: &str, thread: Option<&str>, write: bool) -> Result<Checkout> {
        let path = crate::checkout::resolve(self, project, thread, write)?;
        // Tie the opened descriptor to the registered inode, including if the
        // directory is replaced between checkout resolution and openat.
        let identity = match thread {
            Some(id) => self.db.local("checkoutIdentity", id)?,
            None => self.db.local("bindingIdentity", project)?,
        }
        .ok_or_else(unavailable)?;
        Ok(Checkout { path, identity })
    }

    pub(crate) fn list_files(&self, p: ListFiles) -> Result<FileList> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        let path = directory_path(p.path)?;
        let limit = limit(p.limit, 200, 500)?;
        let mut remaining = MAX_ENTRIES;
        let mut list = checkout.list(&path, &mut remaining)?;
        list.truncated |= list.entries.len() > limit;
        list.entries.truncate(limit);
        Ok(list)
    }
    pub(crate) fn read_file(&self, p: ReadFile) -> Result<FileText> {
        self.files(&p.project_id, p.thread_id.as_deref(), false)?
            .read(&p.path, MAX_TEXT)
    }
    pub(crate) fn watch_file(&self, p: WatchFile) -> Result<FileState> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        let version = match checkout.read(&p.path, MAX_TEXT) {
            Ok(file) => Some(file.version),
            Err(Error(_, "not_found", _)) => None,
            Err(e) => return Err(e),
        };
        Ok(FileState {
            path: p.path,
            exists: version.is_some(),
            changed: version != p.version,
            version,
        })
    }
    pub(crate) fn search_files(&self, p: SearchFiles) -> Result<FileMatches> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        if p.query.trim().is_empty() || p.query.len() > 256 || p.query.contains(['\r', '\n', '\0'])
        {
            return Err(Error::invalid(
                "Choose a single-line query of 1 to 256 bytes",
            ));
        }
        checkout.search(directory_path(p.path)?, &p.query, limit(p.limit, 50, 100)?)
    }
    pub(crate) fn write_file(&mut self, p: WriteFile) -> Result<FileSaved> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), true)?;
        let saved = checkout.replace(&p.path, &p.version, &p.text)?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(saved)
    }
}

fn read_flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY
}
fn same(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino
}
fn entry(parent: &File, name: &str) -> Result<Stat> {
    let stat = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW).map_err(io)?;
    if stat.st_dev != fstat(parent).map_err(io)?.st_dev {
        return Err(Error::forbidden());
    }
    match FileType::from_raw_mode(stat.st_mode) {
        FileType::Directory => Ok(stat),
        FileType::RegularFile if stat.st_nlink == 1 => Ok(stat),
        _ => Err(Error::forbidden()),
    }
}
fn child(parent: &File, name: &str, directory: bool) -> Result<File> {
    let stat = entry(parent, name)?;
    if (FileType::from_raw_mode(stat.st_mode) == FileType::Directory) != directory {
        return Err(invalid_path());
    }
    let flags = if directory {
        read_flags() | OFlags::DIRECTORY
    } else {
        read_flags()
    };
    let file = File::from(openat(parent, name, flags, Mode::empty()).map_err(io)?);
    let opened = fstat(&file).map_err(io)?;
    if !same(&stat, &opened) || (!directory && opened.st_nlink != 1) {
        return Err(stale());
    }
    Ok(file)
}
fn ensure_named(parent: &File, name: &str, file: &File) -> Result<()> {
    if !same(&entry(parent, name)?, &fstat(file).map_err(io)?) {
        return Err(stale());
    }
    Ok(())
}

impl Checkout {
    // Every component below the trusted root is a single no-follow open.
    fn directory(&self, path: &str) -> Result<File> {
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
                dir = child(&dir, name, true)?;
            }
        }
        Ok(dir)
    }
    fn verify(&self, path: &str, dir: &File) -> Result<()> {
        let current = self.directory(path)?;
        if !same(&fstat(&current).map_err(io)?, &fstat(dir).map_err(io)?) {
            return Err(stale());
        }
        Ok(())
    }

    fn read(&self, path: &str, max: usize) -> Result<FileText> {
        validate(path)?;
        let (folder, name) = split(path);
        let dir = self.directory(folder)?;
        let file = child(&dir, name, false)?;
        let snapshot = snapshot(&file, path, max)?;
        ensure_named(&dir, name, &file)?;
        self.verify(folder, &dir)?;
        Ok(snapshot)
    }

    fn list(&self, path: &str, remaining: &mut usize) -> Result<FileList> {
        let dir = self.directory(path)?;
        let mut list = FileList {
            entries: Vec::new(),
            truncated: false,
        };
        for item in Dir::read_from(&dir).map_err(io)? {
            let item = item.map_err(io)?;
            let raw = item.file_name();
            if matches!(raw.to_bytes(), b"." | b"..") {
                continue;
            }
            if *remaining == 0 {
                list.truncated = true;
                break;
            }
            *remaining -= 1;
            let Ok(name) = raw.to_str() else { continue };
            if !visible(name) {
                continue;
            }
            let relative = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}/{name}")
            };
            if relative.len() > MAX_PATH || relative.split('/').count() > MAX_DEPTH {
                list.truncated = true;
                continue;
            }
            let Ok(stat) = entry(&dir, name) else {
                continue;
            };
            let (kind, size) = if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
                (EntryKind::Directory, None)
            } else {
                (EntryKind::File, Some(stat.st_size as u64))
            };
            list.entries.push(FileEntry {
                path: relative,
                kind,
                size,
            });
        }
        self.verify(path, &dir)?;
        list.entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(list)
    }
}

fn snapshot(file: &File, path: &str, max: usize) -> Result<FileText> {
    use std::os::unix::fs::FileExt;
    let before = file.metadata().map_err(io)?;
    if !before.is_file() || before.nlink() != 1 {
        return Err(Error::forbidden());
    }
    if before.len() > max as u64 {
        return Err(too_large());
    }
    let mut bytes = vec![0; before.len() as usize];
    file.read_exact_at(&mut bytes, 0).map_err(|_| stale())?;
    let after = file.metadata().map_err(io)?;
    if before.len() != after.len()
        || after.nlink() != 1
        || (
            before.mtime(),
            before.mtime_nsec(),
            before.ctime(),
            before.ctime_nsec(),
        ) != (
            after.mtime(),
            after.mtime_nsec(),
            after.ctime(),
            after.ctime_nsec(),
        )
    {
        return Err(stale());
    }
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

fn revision(m: &Metadata, path: &str, text: &str) -> String {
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

impl Checkout {
    fn search(&self, path: String, query: &str, limit: usize) -> Result<FileMatches> {
        let mut result = FileMatches {
            matches: Vec::new(),
            truncated: false,
        };
        let mut dirs = vec![path];
        let mut remaining = MAX_ENTRIES;
        let mut budget = MAX_SEARCH;
        while let Some(dir) = dirs.pop() {
            let list = self.list(&dir, &mut remaining)?;
            result.truncated |= list.truncated;
            for entry in list.entries {
                let Some(size) = entry.size else {
                    dirs.push(entry.path);
                    continue;
                };
                if size > MAX_TEXT as u64 {
                    result.truncated = true;
                    continue;
                }
                if size > budget as u64 {
                    result.truncated = true;
                    return Ok(result);
                }
                // Charge the full read even for invalid text, and cap each
                // actual read at that amount if the file grows concurrently.
                budget -= size as usize;
                let Ok(file) = self.read(&entry.path, size as usize) else {
                    continue;
                };
                for (line_number, line) in file.text.lines().enumerate() {
                    let Some(start) = line.find(query) else {
                        continue;
                    };
                    if result.matches.len() == limit {
                        result.truncated = true;
                        return Ok(result);
                    }
                    let prefix = &line[..start];
                    let left = prefix.char_indices().rev().nth(63).map_or(0, |(i, _)| i);
                    let end = start + query.len();
                    let right = end
                        + line[end..]
                            .char_indices()
                            .nth(96)
                            .map_or(line.len() - end, |(i, _)| i);
                    result.matches.push(FileMatch {
                        path: entry.path.clone(),
                        line: line_number + 1,
                        column: prefix.chars().count() + 1,
                        preview: line[left..right].into(),
                    });
                }
            }
            if remaining == 0 && !dirs.is_empty() {
                result.truncated = true;
                break;
            }
        }
        Ok(result)
    }

    fn replace(&self, path: &str, expected: &str, text: &str) -> Result<FileSaved> {
        validate(path)?;
        if text.len() > MAX_TEXT {
            return Err(too_large());
        }
        if text.contains('\0') {
            return Err(text_only());
        }
        let (folder, name) = split(path);
        let dir = self.directory(folder)?;
        let old = child(&dir, name, false)?;
        old.try_lock().map_err(|_| crate::threads::busy())?;
        if snapshot(&old, path, MAX_TEXT)?.version != expected {
            return Err(stale());
        }
        let meta = old.metadata().map_err(io)?;
        self.verify(folder, &dir)?;
        let mut staged = Staged::new(&dir)?;
        let created = staged.file.metadata().map_err(io)?;
        if meta.uid() != created.uid()
            || meta.gid() != created.gid()
            || meta.mode() & 0o7200 != 0o200
        {
            return Err(Error::forbidden());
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
        self.verify(folder, &dir)?;
        ensure_named(&dir, name, &old)?;
        ensure_named(&dir, &staged.name, &staged.file)?;
        self.publish(staged, &old, path, expected, saved)
    }

    fn publish(
        &self,
        staged: Staged<'_>,
        old: &File,
        path: &str,
        expected: &str,
        saved: String,
    ) -> Result<FileSaved> {
        let dir = staged.parent;
        let (folder, name) = split(path);
        // Never write or truncate an existing inode. Atomic exchange requires
        // both names to exist and preserves whatever was actually displaced.
        // Fail closed on filesystems without this primitive.
        staged.exchange(name)?;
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
            if ours() {
                staged.exchange(name)?;
                return Err(stale());
            }
            return Err(Error::conflict(
                "file_recovery",
                "Concurrent save. Inspect the file and hidden .lil-code backup",
            ));
        }
        ensure_named(dir, &staged.name, old)?;
        unlinkat(dir, &staged.name, AtFlags::empty()).map_err(io)?;
        dir.sync_all().map_err(io)?;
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
        let name = format!(".lil-code-{}", crate::uid());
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

    fn checkout(path: PathBuf) -> Checkout {
        Checkout {
            identity: crate::threads::identity(&path).unwrap(),
            path,
        }
    }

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

            let checkout = checkout(work);
            let path = "src/file";
            let dir = checkout.directory("src").unwrap();
            let old = child(&dir, "file", false).unwrap();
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
                    .publish(staged, &old, path, &expected, saved)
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

    #[test]
    fn text_size_directory_budget_and_lock_limits_are_enforced() {
        let root = tempdir().unwrap();
        let checkout = checkout(root.path().to_owned());
        let path = root.path().join("例.txt");
        fs::write(&path, "one").unwrap();
        let version = checkout.read("例.txt", MAX_TEXT).unwrap().version;
        for invalid in ["bad\0text".to_owned(), "x".repeat(MAX_TEXT + 1)] {
            assert!(checkout.replace("例.txt", &version, &invalid).is_err());
        }
        let locked = File::open(&path).unwrap();
        locked.try_lock().unwrap();
        assert!(matches!(
            checkout.replace("例.txt", &version, "two"),
            Err(Error(_, "busy", _))
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        assert!(checkout.list("", &mut 0).unwrap().truncated);

        let data = vec![b'x'; MAX_TEXT];
        for n in 0..=MAX_SEARCH / MAX_TEXT {
            fs::write(root.path().join(format!("entry-{n}")), &data).unwrap();
        }
        let result = checkout.search(String::new(), "no matches", 50).unwrap();
        assert!(result.matches.is_empty() && result.truncated);
    }
}
