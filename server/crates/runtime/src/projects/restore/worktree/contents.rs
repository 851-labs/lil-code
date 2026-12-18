//! Git status respects skip-worktree and stat caches. Independently compare
//! every ordinary tracked file to its blob, and reject unexpected entries,
//! including empty directories and ignored files.
use super::super::{digest, plain_metadata};
use super::{changed, unavailable};
use crate::{
    error::Result,
    projects::git::{checked, git, run_with_input},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    time::Instant,
};

struct Tracked<'a> {
    path: &'a str,
    hash: &'a str,
    executable: bool,
}

pub(super) fn verify(folder: &Path, deadline: Instant) -> Result<String> {
    let raw = checked(
        git(folder).args(["ls-files", "--stage", "-v", "-z", "--"]),
        deadline,
    )?;
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for entry in raw.split(|b| *b == 0).filter(|e| !e.is_empty()) {
        let tracked = parse_entry(entry)?;
        let absolute = folder.join(tracked.path);
        dirs.extend(
            absolute
                .ancestors()
                .skip(1)
                .take_while(|p| *p != folder)
                .map(Path::to_owned),
        );
        files.insert(absolute, tracked);
    }
    verify_layout(folder, dirs, &files, deadline)?;
    verify_blobs(folder, &files.into_values().collect::<Vec<_>>(), deadline)?;
    Ok(digest(&raw))
}

fn parse_entry(entry: &[u8]) -> Result<Tracked<'_>> {
    let (meta, path) = std::str::from_utf8(entry)
        .map_err(|_| changed())?
        .split_once('\t')
        .ok_or_else(changed)?;
    let mut fields = meta.split(' ');
    if fields.next() != Some("H")
        || path.starts_with('"')
        || path.len() > 4096
        || path.split('/').count() > 64
        || path.split('/').any(|c| c.eq_ignore_ascii_case(".git"))
        || path.chars().any(char::is_control)
        || !Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(changed());
    }
    let executable = match fields.next() {
        Some("100644") => false,
        Some("100755") => true,
        _ => return Err(changed()),
    };
    let hash = fields.next().ok_or_else(changed)?;
    if fields.next() != Some("0") {
        return Err(changed());
    }
    Ok(Tracked {
        path,
        hash,
        executable,
    })
}

fn verify_layout(
    folder: &Path,
    mut dirs: BTreeSet<PathBuf>,
    files: &BTreeMap<PathBuf, Tracked<'_>>,
    deadline: Instant,
) -> Result<()> {
    let mut stack = vec![folder.to_owned()];
    let mut remaining = 64 * 1024 * 1024_u64;
    let mut visited = 0;
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(|_| unavailable())? {
            if Instant::now() >= deadline {
                return Err(unavailable());
            }
            let path = entry.map_err(|_| unavailable())?.path();
            if path == folder.join(".git") {
                continue;
            }
            let m = path.symlink_metadata().map_err(|_| unavailable())?;
            if m.is_dir() && dirs.remove(&path) {
                stack.push(path);
            } else if m.is_file()
                && m.nlink() == 1
                && files
                    .get(&path)
                    .is_some_and(|entry| entry.executable == (m.mode() & 0o111 != 0))
            {
                let f = OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(path)
                    .map_err(|_| changed())?;
                if !plain_metadata(&f) {
                    return Err(changed());
                }
                visited += 1;
                remaining = remaining.checked_sub(m.len()).ok_or_else(unavailable)?;
            } else {
                return Err(changed());
            }
        }
    }
    if !dirs.is_empty() || visited != files.len() {
        return Err(changed());
    }
    Ok(())
}

fn verify_blobs(folder: &Path, entries: &[Tracked<'_>], deadline: Instant) -> Result<()> {
    for chunk in entries.chunks(64) {
        let mut input = String::new();
        let mut expected = String::new();
        for entry in chunk {
            input.push_str(entry.path);
            input.push('\n');
            expected.push_str(entry.hash);
            expected.push('\n');
        }
        let out = run_with_input(
            git(folder).args(["hash-object", "--no-filters", "--stdin-paths"]),
            expected.len(),
            deadline,
            Some(input.as_bytes()),
        )?;
        if out.truncated || !out.status.success() || out.bytes != expected.as_bytes() {
            return Err(changed());
        }
    }
    Ok(())
}
