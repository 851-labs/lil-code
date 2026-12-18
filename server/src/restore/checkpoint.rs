//! Recover one working file using the exact reviewed patch. Only digests,
//! modes and identities are saved privately. The old text must be recoverable
//! from the reviewed hunks and match the bytes hashed before execution.
use super::{plain_metadata, stale};
use crate::{
    Change,
    api::Call,
    checkout,
    db::Db,
    error::{Error, Result},
    git::{checked, git, head, repository},
    uid,
};
use lil_code_protocol::*;
use rustix::{
    fs::{self, AtFlags, Dir, Mode, OFlags, RenameFlags},
    io::Errno,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, Permissions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const MAX_FILE: usize = 96 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_SCAN: usize = 16 * 1024 * 1024;
type Identity = (u64, u64);

fn unsupported() -> Error {
    Error::conflict(
        "restore_unavailable",
        "No verified complete text checkpoint for this file",
    )
}
fn digest(value: impl AsRef<[u8]>) -> String {
    blake3::hash(value.as_ref()).to_hex().to_string()
}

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

fn namesafe(name: &str) -> bool {
    !name.starts_with('.')
        && !name.chars().any(char::is_control)
        && !crate::protection::sensitive(name)
}

fn target(root: &Path, path: &str) -> Result<(File, String)> {
    if path.len() > 4096 || path.split('/').count() > 64 || !path.split('/').all(namesafe) {
        return Err(unsupported());
    }
    let path = Path::new(path);
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::DIRECTORY | OFlags::NOFOLLOW;
    let mut dir = File::from(fs::open(root, flags, Mode::empty()).map_err(|_| stale())?);
    for c in path.parent().ok_or_else(unsupported)?.components() {
        let Component::Normal(name) = c else {
            return Err(unsupported());
        };
        dir = File::from(fs::openat(&dir, name, flags, Mode::empty()).map_err(|_| stale())?);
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
    Ok((dir, name.to_string()))
}

fn identity(dir: &File) -> Result<Identity> {
    let m = dir.metadata().map_err(|_| stale())?;
    Ok((m.dev(), m.ino()))
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Mark {
    hash: String,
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
struct Image {
    mark: Option<Mark>,
    text: Zeroizing<String>,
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
    // SAFETY: geteuid is a parameterless query.
    if !m.is_file()
        || m.nlink() != 1
        || m.mode() & 0o7000 != 0
        || m.uid() != unsafe { libc::geteuid() }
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
        let (top, _) = target(root, "placeholder")?;
        parents.insert(String::new(), Manifest::scan(&top, &mut slots)?);
        for raw in names.split(|b| *b == 0).take(MAX_ENTRIES) {
            if Instant::now() >= deadline || bytes == 0 {
                break;
            }
            let Ok(path) = std::str::from_utf8(raw) else {
                continue;
            };
            let Ok((dir, name)) = target(root, path) else {
                continue;
            };
            let prefix = &path[..path.len() - name.len()];
            if !parents.contains_key(prefix) {
                parents.insert(prefix.to_owned(), Manifest::scan(&dir, &mut slots)?);
            }
            if let Ok(Image {
                mark: Some(mark),
                text,
            }) = image(&dir, &name, bytes)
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
            let Ok((dir, name)) = target(root, path) else {
                continue;
            };
            let Some(manifest) = self.parents.get(&path[..path.len() - name.len()]) else {
                continue;
            };
            if manifest.parent != identity(&dir)? {
                continue;
            }
            let before = self.files.remove(path);
            if before.is_none()
                && (!name.is_ascii()
                    || !manifest
                        .occupied
                        .as_ref()
                        .is_some_and(|names| !names.contains(&name.to_ascii_lowercase())))
            {
                continue;
            }
            let Ok(after) = image(&dir, &name, MAX_FILE) else {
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
}
impl Entry {
    fn reconstruct(&self, file: &FileChange, current: &str) -> Result<Zeroizing<String>> {
        if file.truncated || (self.before.is_none() && self.after.is_none()) {
            return Err(unsupported());
        }
        let text = reverse(&file.patch, current).ok_or_else(unsupported)?;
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

// Interpret only unified hunk bodies. Ignore patch paths, metadata and
// optional hunk headings entirely. Validate both sides and the prior digest.
fn range(token: &str, sign: char) -> Option<(usize, usize)> {
    let field = token.strip_prefix(sign)?;
    let (start, count) = field.split_once(',').unwrap_or((field, "1"));
    let count = count.parse().ok()?;
    let start = start
        .parse::<usize>()
        .ok()?
        .checked_sub(usize::from(count != 0))?;
    Some((start, count))
}
fn reverse(patch: &str, current: &str) -> Option<Zeroizing<String>> {
    let source: Vec<&str> = current.split_inclusive('\n').collect();
    let mut patch = patch.split_inclusive('\n').peekable();
    let mut old = Zeroizing::new(String::new());
    let (mut i, mut j) = (0usize, 0usize);
    let mut started = false;
    while let Some(line) = patch.next() {
        let Some(header) = line.strip_prefix("@@ ") else {
            if started {
                return None;
            }
            continue;
        };
        let mut fields = header.split_ascii_whitespace();
        let (old_at, old_count) = range(fields.next()?, '-')?;
        let (new_at, new_count) = range(fields.next()?, '+')?;
        if fields.next()? != "@@" || old_at.checked_sub(i)? != new_at.checked_sub(j)? {
            return None;
        }
        started = true;
        for unchanged in source.get(j..new_at)? {
            old.push_str(unchanged);
        }
        i = old_at;
        j = new_at;
        let end_old = i.checked_add(old_count)?;
        let end_new = j.checked_add(new_count)?;
        while i < end_old || j < end_new {
            let part = patch.next()?;
            let mut content = part.get(1..)?;
            if patch
                .peek()
                .is_some_and(|s| s.trim_end() == "\\ No newline at end of file")
            {
                patch.next()?;
                content = content.strip_suffix('\n')?;
            }
            let op = part.as_bytes()[0];
            if !matches!(op, b'+' | b'-' | b' ') {
                return None;
            }
            if op != b'-' {
                if *source.get(j)? != content {
                    return None;
                }
                j += 1;
            }
            if op != b'+' {
                old.push_str(content);
                i += 1;
            }
        }
        if i != end_old || j != end_new {
            return None;
        }
    }
    for line in source.get(j..)? {
        old.push_str(line);
    }
    started.then_some(old)
}

struct Plan {
    preview: RestorePreview,
    entry: Entry,
    restored: Zeroizing<String>,
    root: PathBuf,
    dir: File,
    name: String,
}

impl Call<'_> {
    fn restore_plan(&self, p: PreviewRestore) -> Result<Plan> {
        let root = checkout::resolve(self, &p.project_id, Some(&p.thread_id), true)?;
        let t: Thread = self.db.get("thread", &p.thread_id)?;
        if t.status.active() {
            return Err(crate::threads::busy());
        }
        if t.owner_id != self.db.id() || t.project_id != p.project_id || t.access != Access::Edit {
            return Err(Error::forbidden());
        }
        let patch = self.review(Review {
            thread_id: p.thread_id.clone(),
            turn_id: Some(p.turn_id.clone()),
        })?;
        if !patch.available {
            return Err(unsupported());
        }
        let change = patch
            .files
            .into_iter()
            .find(|f| f.path == p.path)
            .ok_or_else(unsupported)?;
        let mut saved = self
            .db
            .local::<Checkpoint>("restore", &p.turn_id)?
            .ok_or_else(unsupported)?;
        let entry = saved
            .entries
            .remove(&digest(&p.path))
            .ok_or_else(unsupported)?;
        let (dir, name) = target(&root, &p.path)?;
        let current = image(&dir, &name, MAX_FILE)?;
        if current.mark != entry.after
            || identity(&dir)? != entry.parent
            || revision(&root, Instant::now() + Duration::from_secs(2))? != saved.revision
        {
            return Err(stale());
        }
        let restored = entry.reconstruct(&change, &current.text)?;
        let action = match (&entry.before, &entry.after) {
            (Some(_), Some(_)) => "replace",
            (None, Some(_)) => "remove",
            (Some(_), None) => "recreate",
            _ => return Err(unsupported()),
        };
        let expected_state = digest(serde_json::to_vec(&(
            &p,
            &t.turn_id,
            &entry,
            &saved.revision,
        ))?);
        let preview = RestorePreview {
            action: action.into(),
            change,
            expected_state,
        };
        Ok(Plan {
            root,
            preview,
            entry,
            restored,
            dir,
            name,
        })
    }
    pub(crate) fn preview_restore(&self, p: PreviewRestore) -> Result<RestorePreview> {
        self.restore_plan(p).map(|plan| plan.preview)
    }
    pub(crate) fn restore_file(&mut self, p: RestoreFile) -> Result<Ack> {
        let plan = self.restore_plan(PreviewRestore {
            project_id: p.project_id.clone(),
            thread_id: p.thread_id,
            turn_id: p.turn_id,
            path: p.path,
        })?;
        if plan.preview.expected_state != p.expected_state {
            return Err(stale());
        }
        plan.apply()?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(Ack { ok: true })
    }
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

impl Plan {
    fn apply(self) -> Result<()> {
        let dir = &self.dir;
        let name = self.name.as_str();
        let temp = format!(".lil-restore-{}", uid());
        let temp = temp.as_str();
        let after = &self.entry.after;
        let staged = self
            .entry
            .before
            .as_ref()
            .map(|before| stage(dir, temp, before, &self.restored))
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
        if !target(&self.root, &self.preview.change.path)
            .and_then(|(dir, _)| identity(&dir))
            .is_ok_and(|id| id == self.entry.parent)
            || !image(dir, name, MAX_FILE).is_ok_and(|im| im.mark == *after)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_incomplete_and_misaligned_hunks() {
        let patch = "@@ -1,2 +1,2 @@\n-a\n+b\n c\n";
        assert_eq!(&**reverse(patch, "b\nc\n").unwrap(), "a\nc\n");
        assert!(reverse(patch, "d\nc\n").is_none());
        assert!(reverse(patch, "b\n").is_none());
        assert!(reverse("@@ -1 +1 @@\n-a\n", "b\n").is_none());
        assert!(reverse("@@ -99 +1 @@\n-a\n+b\n", "b\n").is_none());
        assert!(reverse("@@ -1 +1 @@\n-a\n+b\n+extra\n", "b\n").is_none());
        assert!(reverse("@@ -18446744073709551615 +1 @@\n-a\n+b\n", "b\n").is_none());
    }
    #[test]
    fn validate_mixed_newlines_and_non_contiguous_changes() {
        let patch = "--- a/main\n+++ b/main\n@@ -1 +1,2 @@\n-first\r\n+other\r\n+extra\r\n@@ -3,2 +4 @@\n-end\n-last\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
        assert_eq!(
            &**reverse(patch, "other\r\nextra\r\nmiddle\nnew").unwrap(),
            "first\r\nmiddle\nend\nlast"
        );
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
