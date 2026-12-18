//! Compare each turn with its own in-memory baseline. Exclude unrelated
//! edits and withhold patches without a safe comparison base.
use super::{checked, diff, git, head, patch::render, repository, unavailable};
use crate::{
    Error, Result,
    protection::{Checked, sensitive},
};
use lil_code_protocol::FileChange;
use std::{
    collections::BTreeMap,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const REVIEW_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_DIRTY_PATHS: usize = 4096;
pub(super) const MAX_FILES: usize = 128;
pub(super) const MAX_PATCH: usize = 96 * 1024;
pub(super) const MAX_REVIEW: usize = 512 * 1024;

/// Per-turn memory only. Never serialize or log this snapshot. Up to
/// MAX_REVIEW bytes of prior working content, zeroized on drop, plus
/// bounded metadata for up to 4096 changed paths.
pub(crate) struct Baseline(Option<Checkout>);

struct Checkout {
    root: PathBuf,
    head: Option<String>,
    dirty: BTreeMap<String, Fingerprint>,
}

/// Bounded file changes for one completed turn.
pub struct Changes {
    /// Reviewed hunks for each visible changed path.
    pub files: Vec<FileChange>,
    /// A protected path was omitted from the review.
    pub omitted: bool,
    /// Verified undo metadata for local storage only. Never replicate it.
    pub checkpoint: Option<crate::Checkpoint>,
    /// Subset of files that were already dirty and changed again during this turn.
    pub preexisting: Vec<String>,
}

#[derive(PartialEq)]
pub(super) enum Fingerprint {
    Absent,
    Protected,
    Content(Zeroizing<Vec<u8>>, u32),
    Metadata {
        length: u64,
        mode: u32,
        modified: (i64, i64),
        inode: u64,
    },
}

pub(super) type ChangedPaths = BTreeMap<String, ChangeKind>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ChangeKind {
    Added,
    Deleted,
    TypeChanged,
    Conflicted,
    Modified,
    Untracked,
    // A staged deletion and a new untracked file under the same name.
    Replaced,
}

impl ChangeKind {
    pub(super) fn status(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::TypeChanged => "typeChanged",
            Self::Conflicted => "conflicted",
            Self::Modified | Self::Replaced => "modified",
            Self::Untracked => "untracked",
        }
    }
}

/// Take fingerprints before imposing any review limits. A truncated list
/// must never promote a pre-existing dirty path into a new file.
pub(crate) fn baseline(folder: &Path) -> Result<Baseline> {
    let deadline = Instant::now() + REVIEW_TIMEOUT;
    let root = folder.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Ok(Baseline(None));
    }
    let head = head(&root, deadline)?;
    let paths = paths_in_checkout(&root, head.as_deref(), deadline)?;
    if paths.len() > MAX_DIRTY_PATHS {
        return Ok(Baseline(None));
    }
    let mut dirty = BTreeMap::new();
    let mut budget = MAX_REVIEW as u64;
    for path in paths.into_keys() {
        if Instant::now() >= deadline {
            return Ok(Baseline(None));
        }
        let mark = fingerprint(&root, &path, &mut budget)?;
        dirty.insert(path, mark);
    }
    Ok(Baseline(Some(Checkout { root, head, dirty })))
}

/// A missing repository or changed HEAD makes review unavailable. Already
/// dirty paths that changed again appear in preexisting. Their patches use
/// the turn-start bytes where safe, or are empty with truncated=true.
pub(crate) fn changes(folder: &Path, before: &Baseline) -> Result<Option<Changes>> {
    let Some(prior) = &before.0 else {
        return Ok(None);
    };
    let deadline = Instant::now() + REVIEW_TIMEOUT;
    let root = folder.canonicalize().map_err(|_| unavailable())?;
    if root != prior.root || !repository(&root, deadline)? || head(&root, deadline)? != prior.head {
        return Ok(None);
    }
    let mut paths = paths_in_checkout(&root, prior.head.as_deref(), deadline)?;

    for (path, old) in &prior.dirty {
        if matches!(old, Fingerprint::Protected) {
            paths.remove(path);
            continue;
        }
        if Instant::now() >= deadline {
            return Ok(None);
        }
        // Keep each original comparison mode even when an earlier file
        // grows or shrinks and changes the total byte budget.
        let mut budget = match old {
            Fingerprint::Content(text, _) => text.len() as u64,
            _ => 0,
        };
        let current = fingerprint(&root, path, &mut budget)?;
        if matches!(current, Fingerprint::Protected) {
            return Ok(None);
        }
        if *old == current {
            paths.remove(path);
            continue;
        }
        // A previously dirty file may now be clean, or an untracked
        // file may have disappeared. Both matter to a turn review.
        let status = match (old, &current) {
            (_, Fingerprint::Absent) => ChangeKind::Deleted,
            (Fingerprint::Absent, _) => ChangeKind::Added,
            _ => ChangeKind::Modified,
        };
        paths.insert(path.clone(), status);
    }
    // A new protected filename should not discard unrelated, verified
    // file restores. Never inspect its contents or publish its name.
    // Structural alias failures still withhold the entire review.
    let count = paths.len();
    paths.retain(|path, _| !sensitive(path));
    let omitted = count != paths.len();
    if omitted && paths.is_empty() {
        return Ok(None);
    }
    let mut changes = render(&root, prior.head.as_deref(), paths, &prior.dirty, deadline)?;
    changes.omitted = omitted;
    Ok(Some(changes))
}

fn fingerprint(root: &Path, path: &str, budget: &mut u64) -> Result<Fingerprint> {
    let Ok(checked) = Checked::new(root, path) else {
        return Ok(Fingerprint::Protected);
    };
    let full = root.join(path);
    let parent = full.parent().ok_or_else(unavailable)?;
    match parent.canonicalize() {
        Ok(p) if p == parent => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Fingerprint::Absent),
        _ => return Err(unavailable()),
    }
    let m = match full.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Fingerprint::Absent),
        _ => return Err(unavailable()),
    };
    if m.is_file() && m.len() <= (MAX_PATCH as u64).min(*budget) {
        let Some(content) = checked.read(m.len())? else {
            return Err(unavailable());
        };
        if content.bytes.len() as u64 != m.len() {
            return Err(unavailable());
        }
        *budget -= m.len();
        return Ok(Fingerprint::Content(content.bytes, m.mode()));
    }
    Ok(Fingerprint::Metadata {
        length: m.len(),
        mode: m.mode(),
        modified: (m.mtime(), m.mtime_nsec()),
        inode: m.ino(),
    })
}

fn names(data: &[u8]) -> impl Iterator<Item = Result<&str>> {
    data.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| std::str::from_utf8(s).map_err(|_| Error::Invalid("Git paths must be UTF-8")))
}

fn paths_in_checkout(root: &Path, head: Option<&str>, deadline: Instant) -> Result<ChangedPaths> {
    let mut paths = BTreeMap::new();
    if let Some(hash) = head {
        let raw = checked(
            diff(root, false).args(["--name-status", "-z", hash, "--"]),
            deadline,
        )?;
        let mut fields = names(&raw);
        while let Some(code) = fields.next() {
            let status = match code? {
                "A" => ChangeKind::Added,
                "D" => ChangeKind::Deleted,
                "T" => ChangeKind::TypeChanged,
                "U" => ChangeKind::Conflicted,
                "M" => ChangeKind::Modified,
                _ => return Err(unavailable()),
            };
            let path = fields.next().ok_or_else(unavailable)??;
            paths.insert(path.to_owned(), status);
        }
    } else {
        for path in names(&checked(
            git(root).args(["ls-files", "--cached", "-z", "--"]),
            deadline,
        )?) {
            let path = path?;
            if root.join(path).symlink_metadata().is_ok() {
                paths.insert(path.to_owned(), ChangeKind::Added);
            }
        }
    }
    for path in names(&checked(
        git(root).args(["ls-files", "--others", "--exclude-standard", "-z", "--"]),
        deadline,
    )?) {
        // A staged deletion can coexist with a new untracked file
        // under the same name. Keep both halves in one review entry.
        paths
            .entry(path?.to_owned())
            .and_modify(|status| {
                if *status == ChangeKind::Deleted {
                    *status = ChangeKind::Replaced;
                }
            })
            .or_insert(ChangeKind::Untracked);
    }
    Ok(paths)
}

// Full HEAD comparison only for isolated fixture tests.
#[cfg(test)]
pub(super) fn capture(folder: &Path) -> Result<Vec<FileChange>> {
    let deadline = Instant::now() + REVIEW_TIMEOUT;
    let root = folder.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Ok(vec![]);
    }
    let head = head(&root, deadline)?;
    let paths = paths_in_checkout(&root, head.as_deref(), deadline)?;
    Ok(render(&root, head.as_deref(), paths, &BTreeMap::new(), deadline)?.files)
}
