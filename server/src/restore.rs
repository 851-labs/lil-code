//! Owner-local worktree cleanup and undo. Never infer ownership from a path
//! sent by a client. Never run a reset, a forced removal or a global prune.
mod checkpoint;
pub(crate) use checkpoint::{Checkpoint, Snapshot};

use crate::{
    Change,
    api::Call,
    checkout,
    error::{Error, Result},
    git::{checked, git, pointer, repository, run_with_input},
    threads::{busy, identity},
};
use lil_code_protocol::*;
use rustix::fs::{AtFlags, Mode, OFlags, open, openat, statat, unlinkat};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path},
    time::{Duration, Instant},
};
use uuid::Uuid;

fn unavailable() -> Error {
    Error::conflict(
        "worktree_unavailable",
        "Cannot verify this managed worktree",
    )
}
fn changed() -> Error {
    Error::conflict(
        "worktree_changed",
        "Keep this worktree until its files, commits and Git state have been reviewed",
    )
}
fn stale() -> Error {
    Error::conflict("stale_state", "Checkout changed. Get a new preview")
}

impl Call<'_> {
    // A child or fork can share the owner's worktree. Include every user
    // in the preview so adding one invalidates an old removal request.
    fn affected(&self, t: &Thread) -> Result<Vec<String>> {
        let folder = self.db.profile.join("worktrees").join(&t.thread_id);
        let mut stmt = self
            .db
            .conn
            .prepare("SELECT id FROM private WHERE kind='checkout' AND body=? ORDER BY id")?;
        let users = stmt
            .query_map([serde_json::to_string(&folder)?], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(users)
    }

    pub(crate) fn managed_trees(&self, input: ManagedQuery) -> Result<ManagedList> {
        let root = checkout::resolve(self, &input.project_id, None, false)?;
        let mut worktrees = vec![];
        let deadline = Instant::now() + Duration::from_secs(5);
        for t in self.db.list::<Thread>("thread")? {
            if t.project_id != input.project_id
                || input
                    .thread_id
                    .as_ref()
                    .is_some_and(|id| id != &t.thread_id)
                || t.owner_id != self.db.id()
                || !matches!(t.location, Location::NewWorktree { .. })
                || t.base_commit.is_none()
                || self
                    .db
                    .local::<String>("checkout", &t.thread_id)?
                    .as_deref()
                    != self
                        .db
                        .profile
                        .join("worktrees")
                        .join(&t.thread_id)
                        .to_str()
            {
                continue;
            }
            let affected_thread_ids = self.affected(&t)?;
            let (state, expected_state) =
                match self.disposable(&root, &t, &affected_thread_ids, deadline) {
                    Ok((token, _)) => ("clean", Some(token)),
                    Err(e) if e.1 == "busy" => ("busy", None),
                    Err(e) if e.1 == "worktree_changed" => ("changed", None),
                    Err(_) => ("unavailable", None),
                };
            worktrees.push(ManagedTree {
                thread_id: t.thread_id,
                affected_thread_ids,
                base_commit: t.base_commit.ok_or_else(unavailable)?,
                state: state.into(),
                expected_state,
            });
        }
        Ok(ManagedList { worktrees })
    }

    pub(crate) fn remove_tree(&mut self, p: RemoveTree) -> Result<Ack> {
        let root = checkout::resolve(self, &p.project_id, None, false)?;
        let t: Thread = self.db.get("thread", &p.thread_id)?;
        if t.project_id != p.project_id || t.owner_id != self.db.id() {
            return Err(Error::forbidden());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let users = self.affected(&t)?;
        let (token, admin) = self.disposable(&root, &t, &users, deadline)?;
        if token != p.expected_state {
            return Err(stale());
        }
        let folder = self.db.profile.join("worktrees").join(&t.thread_id);
        // Reserve the Git index and HEAD through deletion. A commit or
        // checkout made while hashing the tree invalidates the preview.
        let metadata = root.join(".git/worktrees").join(&t.thread_id);
        let locks = [
            GitLock::acquire(&metadata, admin, "HEAD.lock")?,
            GitLock::acquire(&metadata, admin, "index.lock")?,
        ];
        if administration(
            &root,
            &folder,
            t.base_commit.as_deref().ok_or_else(unavailable)?,
            &locks,
        )? != admin
            || folder != checkout::resolve(self, &t.project_id, Some(&t.thread_id), true)?
            || !clean(&folder, deadline)?
        {
            return Err(changed());
        }
        // Git also runs its own last check for local changes. In particular
        // do not force through a lock, a submodule or a failed check.
        checked(
            git(&root).args(["worktree", "remove", "--"]).arg(&folder),
            deadline,
        )?;
        for id in users {
            self.db.conn.execute(
                "DELETE FROM private WHERE kind IN ('checkout','checkoutIdentity') AND id=?",
                [id],
            )?;
        }
        self.changed = Some(Change::Project(p.project_id));
        Ok(Ack { ok: true })
    }

    fn disposable(
        &self,
        root: &Path,
        t: &Thread,
        users: &[String],
        deadline: Instant,
    ) -> Result<(String, (u64, u64))> {
        if t.status.active() {
            return Err(busy());
        }
        let mut turns = Vec::with_capacity(users.len());
        for id in users {
            let user: Thread = self.db.get("thread", id)?;
            if user.project_id != t.project_id || user.owner_id != self.db.id() {
                return Err(unavailable());
            }
            if user.status.active() {
                return Err(busy());
            }
            crate::queue::ensure_empty(self.db, id).map_err(|_| busy())?;
            turns.push((id, user.turn_id));
        }
        if !matches!(t.location, Location::NewWorktree { .. })
            || Uuid::parse_str(&t.thread_id).is_err()
            || Instant::now() >= deadline
        {
            return Err(unavailable());
        }
        let base = t.base_commit.as_deref().ok_or_else(unavailable)?;
        if !matches!(base.len(), 40 | 64) || !base.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unavailable());
        }
        let folder = checkout::resolve(self, &t.project_id, Some(&t.thread_id), true)?;
        if folder != self.db.profile.join("worktrees").join(&t.thread_id)
            || folder.canonicalize().ok().as_ref() != Some(&folder)
        {
            return Err(unavailable());
        }
        let admin = administration(root, &folder, base, &[])?;
        if !repository(root, deadline)? || !repository(&folder, deadline)? {
            return Err(unavailable());
        }
        // The initial commit must remain reachable outside this worktree.
        if !checked(
            git(root).args([
                "rev-list",
                "--max-count=1",
                base,
                "--not",
                "--branches",
                "--tags",
                "--remotes",
            ]),
            deadline,
        )?
        .is_empty()
            || !clean(&folder, deadline)?
        {
            return Err(changed());
        }
        let index = verify_contents(&folder, deadline)?;
        let state = (
            &t.thread_id,
            &t.turn_id,
            turns,
            base,
            identity(&folder)?,
            admin,
            index,
        );
        Ok((
            blake3::hash(&serde_json::to_vec(&state)?)
                .to_hex()
                .to_string(),
            admin,
        ))
    }
}

fn clean(folder: &Path, deadline: Instant) -> Result<bool> {
    Ok(checked(
        git(folder).args([
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ]),
        deadline,
    )?
    .is_empty())
}

struct GitLock {
    dir: File,
    file: File,
    name: &'static str,
}
impl GitLock {
    fn acquire(path: &Path, id: (u64, u64), name: &'static str) -> Result<Self> {
        let dir = File::from(
            open(
                path,
                OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
                Mode::empty(),
            )
            .map_err(|_| unavailable())?,
        );
        let meta = dir.metadata().map_err(|_| unavailable())?;
        if (meta.dev(), meta.ino()) != id {
            return Err(stale());
        }
        let file = File::from(
            openat(
                &dir,
                name,
                OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::WRONLY,
                Mode::RUSR | Mode::WUSR,
            )
            .map_err(|_| busy())?,
        );
        Ok(Self { dir, file, name })
    }
    fn owned(&self) -> bool {
        let Ok(meta) = self.file.metadata() else {
            return false;
        };
        meta.len() == 0
            && meta.nlink() == 1
            && statat(&self.dir, self.name, AtFlags::SYMLINK_NOFOLLOW)
                .is_ok_and(|s| s.st_ino == meta.ino())
    }
}
impl Drop for GitLock {
    fn drop(&mut self) {
        if self.owned() {
            let _ = unlinkat(&self.dir, self.name, AtFlags::empty());
        }
    }
}

// Check both directions of the link before invoking Git, and keep Git's
// recursive cleanup confined to the canonical worktrees directory.
fn administration(root: &Path, folder: &Path, base: &str, locks: &[GitLock]) -> Result<(u64, u64)> {
    let common = root.join(".git");
    let admins = common.join("worktrees");
    if admins.canonicalize().ok().as_ref() != Some(&admins) {
        return Err(unavailable());
    }
    let link = folder.join(".git");
    let admin = pointer(&link, "gitdir: ")?;
    if admin.parent() != Some(admins.as_path())
        || admin.file_name() != folder.file_name()
        || pointer(&admin.join("gitdir"), "")? != link
        || pointer(&admin.join("commondir"), "")? != common
    {
        return Err(unavailable());
    }
    let id = identity(&admin)?;
    let regular = |p: &Path| -> Result<()> {
        let m = p.symlink_metadata().map_err(|_| unavailable())?;
        if !m.is_file() || m.nlink() != 1 {
            return Err(unavailable());
        }
        Ok(())
    };
    regular(&link)?;
    regular(&admin.join("index"))?;
    let read = |path: &Path| -> Result<String> {
        regular(path)?;
        let mut value = String::new();
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
            .and_then(|f| f.take(65537).read_to_string(&mut value))
            .map_err(|_| unavailable())?;
        if value.len() > 65536 {
            return Err(unavailable());
        }
        Ok(value)
    };
    if read(&admin.join("HEAD"))?.trim_end() != base {
        return Err(changed());
    }
    for entry in fs::read_dir(&admin).map_err(|_| unavailable())? {
        let path = entry.map_err(|_| unavailable())?.path();
        match path.file_name().and_then(|v| v.to_str()) {
            Some("gitdir" | "commondir" | "HEAD" | "index") => regular(&path)?,
            Some("ORIG_HEAD") if read(&path)?.trim_end() == base => {}
            Some(name @ ("index.lock" | "HEAD.lock"))
                if locks.iter().any(|l| l.name == name && l.owned()) => {}
            Some("refs" | "logs") => {
                identity(&path)?;
                for sub in fs::read_dir(&path).map_err(|_| unavailable())? {
                    let sub = sub.map_err(|_| unavailable())?.path();
                    if sub != admin.join("logs/HEAD") {
                        return Err(changed());
                    }
                    // A detached commit can be reachable from this reflog
                    // alone even after returning HEAD to the original base.
                    for line in read(&sub)?.lines() {
                        let mut fields = line.split(' ');
                        let old = fields.next().ok_or_else(unavailable)?;
                        if fields.next() != Some(base)
                            || (old != base
                                && (old.len() != base.len() || !old.bytes().all(|b| b == b'0')))
                        {
                            return Err(changed());
                        }
                    }
                }
            }
            _ => return Err(changed()),
        }
    }
    if !locks.iter().all(GitLock::owned) {
        return Err(stale());
    }
    Ok(id)
}

// A content hash cannot recover resource forks, custom ACLs or other
// extended attributes. macOS generates provenance on new files itself.
fn plain_metadata(f: &std::fs::File) -> bool {
    let mut names = [0u8; 256];
    match rustix::fs::flistxattr(f, &mut names[..]) {
        Ok(n) => names[..n].split(|&b| b == 0).all(|key| {
            key.is_empty() || (cfg!(target_os = "macos") && key == b"com.apple.provenance")
        }),
        Err(rustix::io::Errno::NOTSUP) => true,
        Err(_) => false,
    }
}

// Git status respects skip-worktree and stat caches. Independently compare
// every ordinary tracked file to its blob, and reject unexpected entries,
// including empty directories and ignored files.
fn verify_contents(folder: &Path, deadline: Instant) -> Result<String> {
    let raw = checked(
        git(folder).args(["ls-files", "--stage", "-v", "-z", "--"]),
        deadline,
    )?;
    let mut files = BTreeMap::new();
    let mut dirs = BTreeSet::new();
    for entry in raw.split(|b| *b == 0).filter(|e| !e.is_empty()) {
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
        let absolute = folder.join(path);
        dirs.extend(
            absolute
                .ancestors()
                .skip(1)
                .take_while(|p| *p != folder)
                .map(Path::to_owned),
        );
        files.insert(absolute, (path, hash, executable));
    }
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
                    .is_some_and(|(_, _, x)| *x == (m.mode() & 0o111 != 0))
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
    let entries = files.into_values().collect::<Vec<_>>();
    for chunk in entries.chunks(64) {
        let mut input = String::new();
        let mut expected = String::new();
        for &(path, hash, _) in chunk {
            input.push_str(path);
            input.push('\n');
            expected.push_str(hash);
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
    Ok(blake3::hash(&raw).to_hex().to_string())
}
