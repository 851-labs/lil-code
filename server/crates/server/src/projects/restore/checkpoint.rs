//! Recover one working file using the exact reviewed patch. Only digests,
//! modes and identities are saved privately. The old text must be recoverable
//! from the reviewed hunks and match the bytes hashed before execution.
mod file;
mod patch;

use super::{Identity, digest, stale, unsupported};
use crate::{
    db::Db,
    error::Result,
    projects::git::{checked, git, head, repository},
};
use file::{Image, Mark, Target, identity, open_root};
use lil_code_protocol::{FileChange, PreviewRestore, RestorePreview};
use rustix::fs::Dir;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_FILE: usize = 96 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_SCAN: usize = 16 * 1024 * 1024;

fn revision(root: &Path, deadline: Instant) -> Result<String> {
    if !repository(root, deadline)? {
        return Err(unsupported());
    }
    let head = head(root, deadline)?;
    let reference = if head.is_some() {
        checked(
            git(root).args(["rev-parse", "--symbolic-full-name", "HEAD"]),
            deadline,
        )?
    } else {
        checked(git(root).args(["symbolic-ref", "HEAD"]), deadline)?
    };
    let index = checked(
        git(root).args(["ls-files", "-v", "--stage", "-z", "--"]),
        deadline,
    )?;
    Ok(digest(serde_json::to_vec(&(
        head,
        reference,
        digest(index),
    ))?))
}

// A complete directory manifest is required before suggesting removal of
// a new file. An ignored or over-budget file must never look newly created.
struct Manifest {
    parent: Identity,
    occupied: Option<BTreeSet<String>>,
}

impl Manifest {
    fn scan(dir: &File, remaining: &mut usize) -> Result<Self> {
        let mut names = BTreeSet::new();
        let mut complete = true;
        for entry in Dir::read_from(dir).map_err(|_| stale())? {
            if *remaining == 0 {
                complete = false;
                break;
            }
            *remaining -= 1;
            let entry = entry.map_err(|_| stale())?;
            let Ok(name) = entry.file_name().to_str() else {
                complete = false;
                break;
            };
            if !name.is_ascii() {
                complete = false;
                break;
            }
            names.insert(name.to_ascii_lowercase());
        }
        Ok(Self {
            parent: identity(dir)?,
            occupied: complete.then_some(names),
        })
    }

    fn missing_before(&self, name: &str) -> bool {
        name.is_ascii()
            && self
                .occupied
                .as_ref()
                .is_some_and(|names| !names.contains(&name.to_ascii_lowercase()))
    }
}

// Git supplies relative paths. Use an empty key for the checkout itself.
fn parent_key(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

pub(crate) struct Snapshot {
    revision: String,
    files: BTreeMap<String, Mark>,
    parents: BTreeMap<String, Manifest>,
}

impl Snapshot {
    pub(crate) fn capture(root: &Path) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(1);
        let revision = revision(root, deadline)?;
        let names = checked(
            git(root).args([
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "-z",
                "--",
            ]),
            deadline,
        )?;
        let mut files = BTreeMap::new();
        let mut parents = BTreeMap::new();
        let mut bytes = MAX_SCAN;
        let mut slots = 2 * MAX_ENTRIES;
        let top = open_root(root)?;
        parents.insert(String::new(), Manifest::scan(&top, &mut slots)?);
        for raw in names.split(|b| *b == 0).take(MAX_ENTRIES) {
            if Instant::now() >= deadline || bytes == 0 {
                break;
            }
            let Ok(path) = std::str::from_utf8(raw) else {
                continue;
            };
            let Ok(target) = Target::open(root, path) else {
                continue;
            };
            let prefix = parent_key(path);
            if !parents.contains_key(prefix) {
                parents.insert(prefix.to_owned(), Manifest::scan(&target.dir, &mut slots)?);
            }
            if let Ok(Image {
                mark: Some(mark),
                text,
            }) = target.read(bytes)
            {
                bytes -= text.len();
                files.insert(path.to_owned(), mark);
            }
        }
        Ok(Self {
            revision,
            files,
            parents,
        })
    }

    pub(crate) fn finish(mut self, root: &Path, files: &[FileChange]) -> Result<Checkpoint> {
        let deadline = Instant::now() + Duration::from_secs(1);
        if revision(root, deadline)? != self.revision {
            return Err(stale());
        }
        let mut entries = BTreeMap::new();
        for file in files {
            if Instant::now() >= deadline {
                break;
            }
            if file.truncated || file.patch.is_empty() {
                continue;
            }
            let path = &file.path;
            let Ok(target) = Target::open(root, path) else {
                continue;
            };
            let Some(manifest) = self.parents.get(parent_key(path)) else {
                continue;
            };
            if manifest.parent != identity(&target.dir)? {
                continue;
            }
            let before = self.files.remove(path);
            if before.is_none() && !manifest.missing_before(&target.name) {
                continue;
            }
            let Ok(after) = target.read(MAX_FILE) else {
                continue;
            };
            let entry = Entry {
                parent: manifest.parent,
                before,
                after: after.mark,
            };
            if entry.reconstruct(file, &after.text).is_ok() {
                entries.insert(digest(path), entry);
            }
        }
        Ok(Checkpoint {
            revision: self.revision,
            entries,
        })
    }
}

// This field order is part of the persisted checkpoint and preview digest.
#[derive(Serialize, Deserialize)]
pub(crate) struct Checkpoint {
    revision: String,
    entries: BTreeMap<String, Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    parent: Identity,
    before: Option<Mark>,
    after: Option<Mark>,
}

impl Checkpoint {
    pub(crate) fn save(&self, db: &Db, turn: &str) -> Result<()> {
        if self.entries.is_empty() {
            return Ok(());
        }
        db.remember("restore", turn, self)?;
        // Retain the newest 128 nonempty local checkpoints. The signed
        // reviews and transcript are independent of this undo window.
        db.conn.execute(
            "DELETE FROM private WHERE kind='restore' AND id IN (
            SELECT p.id FROM private p LEFT JOIN records r ON r.kind='patch' AND r.id=p.id
            WHERE p.kind='restore' ORDER BY r.seq DESC LIMIT -1 OFFSET 128)",
            [],
        )?;
        Ok(())
    }

    pub(super) fn plan(
        mut self,
        root: PathBuf,
        request: &PreviewRestore,
        current_turn: &str,
        change: FileChange,
    ) -> Result<Plan> {
        let entry = self
            .entries
            .remove(&digest(&request.path))
            .ok_or_else(unsupported)?;
        let target = Target::open(&root, &request.path)?;
        let current = target.read(MAX_FILE)?;
        if current.mark != entry.after
            || identity(&target.dir)? != entry.parent
            || revision(&root, Instant::now() + Duration::from_secs(2))? != self.revision
        {
            return Err(stale());
        }
        let restored = entry.reconstruct(&change, &current.text)?;
        let expected_state = digest(serde_json::to_vec(&(
            request,
            current_turn,
            &entry,
            &self.revision,
        ))?);
        let preview = RestorePreview {
            action: entry.action()?.into(),
            change,
            expected_state,
        };
        Ok(Plan {
            root,
            preview,
            entry,
            restored,
            target,
        })
    }
}

impl Entry {
    fn action(&self) -> Result<&'static str> {
        match (&self.before, &self.after) {
            (Some(_), Some(_)) => Ok("replace"),
            (None, Some(_)) => Ok("remove"),
            (Some(_), None) => Ok("recreate"),
            (None, None) => Err(unsupported()),
        }
    }

    fn reconstruct(&self, file: &FileChange, current: &str) -> Result<Zeroizing<String>> {
        if file.truncated || (self.before.is_none() && self.after.is_none()) {
            return Err(unsupported());
        }
        let text = patch::reverse(&file.patch, current).ok_or_else(unsupported)?;
        let valid = match &self.before {
            Some(mark) => digest(&*text) == mark.hash,
            None => text.is_empty() && matches!(file.status.as_str(), "untracked" | "added"),
        };
        if !valid || text.len() > MAX_FILE || text.contains('\0') {
            return Err(unsupported());
        }
        Ok(text)
    }
}

pub(super) struct Plan {
    pub(super) preview: RestorePreview,
    entry: Entry,
    restored: Zeroizing<String>,
    root: PathBuf,
    target: Target,
}

impl Plan {
    pub(super) fn apply(self) -> Result<()> {
        self.target.apply(
            &self.root,
            &self.preview.change.path,
            &self.entry,
            &self.restored,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_checkpoint_round_trips_with_the_same_field_order() {
        let saved = concat!(
            r#"{"revision":"rev","entries":{"pathhash":{"parent":[1,2],"before":{"hash":"digest","#,
            r#""mode":420,"inode":[1,3],"group":4,"modified":[5,6],"changed":[7,8]},"after":null}}}"#,
        );
        let checkpoint: Checkpoint = serde_json::from_str(saved).unwrap();
        assert_eq!(serde_json::to_string(&checkpoint).unwrap(), saved);
    }

    #[test]
    fn checkpoint_contains_no_user_content_and_does_not_treat_ignored_files_as_new() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        checked(
            git(&root).args(["init", "-q", "--template=", "--initial-branch=main"]),
            Instant::now() + Duration::from_secs(8),
        )
        .unwrap();
        std::fs::write(root.join(".gitignore"), "ignored\n").unwrap();
        std::fs::write(root.join("ignored"), "earlier contents\n").unwrap();
        std::fs::write(root.join("draft"), "old private text\n").unwrap();
        let before = Snapshot::capture(&root).unwrap();
        std::fs::write(root.join("draft"), "new private text\n").unwrap();
        std::fs::write(root.join("ignored"), "now visible\n").unwrap();
        let file = FileChange {
            path: "draft".into(),
            status: "modified".into(),
            patch: "@@ -1 +1 @@\n-old private text\n+new private text\n".into(),
            truncated: false,
        };
        let ignored = FileChange {
            path: "ignored".into(),
            status: "untracked".into(),
            patch: "@@ -0,0 +1 @@\n+now visible\n".into(),
            truncated: false,
        };
        let checkpoint = before.finish(&root, &[file, ignored]).unwrap();
        assert_eq!(checkpoint.entries.len(), 1);
        assert!(checkpoint.entries.contains_key(&digest("draft")));
        let private = serde_json::to_string(&checkpoint).unwrap();
        assert!(
            !private.contains("draft")
                && !private.contains("private text")
                && !private.contains("visible")
        );
    }
}
