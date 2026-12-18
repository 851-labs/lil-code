//! The API runs on the blocking pool under the server's existing writer lock.
//! Git owns its own index/ref locks. The state token also detects changes made
//! by another client, an editor or a local Git process between API calls.

use crate::{
    Change, Error, Result,
    api::Call,
    checkout,
    git::{self, checked, unavailable},
    protection::{Checked, Contents},
};
use lil_code_protocol::{
    Ack, Binding, GitBranch, GitBranchChange, GitBranches, GitCommit, GitCommitted, GitFile,
    GitQuery, GitSelection, GitStatus,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

const PATCH_LIMIT: usize = 512 * 1024;
const CONTENT_LIMIT: u64 = 32 * 1024 * 1024;

fn stale() -> Error {
    Error::conflict(
        "stale_git_state",
        "Checkout changed. Refresh git.status and review again",
    )
}

fn command(root: &Path) -> Command {
    let mut cmd = git::git(root);
    for setting in [
        "commit.gpgSign=false",
        "i18n.commitEncoding=UTF-8",
        "core.splitIndex=false",
        "core.untrackedCache=false",
        "add.ignoreErrors=false",
        "core.protectHFS=true",
        "core.protectNTFS=true",
        "checkout.workers=1",
        "status.submoduleSummary=false",
        "status.showStash=false",
        "status.aheadBehind=false",
        "color.ui=false",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd
}

fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(unavailable()),
    }
}

// Ref and reflog directories are write targets. Reject symlinks, hard-linked
// files and special files before invoking Git, including nested branch names.
fn metadata_tree(dir: &Path, depth: usize, left: &mut usize) -> Result<()> {
    if depth > 32 {
        return Err(unavailable());
    }
    for entry in fs::read_dir(dir).map_err(|_| unavailable())? {
        *left = left.checked_sub(1).ok_or_else(unavailable)?;
        let path = entry.map_err(|_| unavailable())?.path();
        let meta = path.symlink_metadata().map_err(|_| unavailable())?;
        if meta.is_dir() {
            if depth > 0
                || matches!(
                    path.file_name().and_then(|f| f.to_str()),
                    Some("refs" | "logs" | "info")
                )
            {
                metadata_tree(&path, depth + 1, left)?;
            }
        } else if !meta.is_file() || meta.nlink() != 1 {
            return Err(unavailable());
        }
    }
    Ok(())
}

// A linked checkout may write only to this project's own Git metadata.
// Never discover a repository above the registered directory or follow a
// replacement .git file into a different project.
fn metadata(root: &Path, source: &Path) -> Result<PathBuf> {
    let common = source.join(".git");
    let marker = root.join(".git");
    if !exists(&marker)? {
        return Err(Error::conflict(
            "not_git",
            "A Git checkout root is required",
        ));
    }
    if !common.symlink_metadata().is_ok_and(|m| m.is_dir())
        || exists(&common.join("commondir"))?
        || exists(&common.join("objects/info/alternates"))?
        || exists(&common.join("objects/info/http-alternates"))?
        || exists(&common.join("info/grafts"))?
    {
        return Err(unavailable());
    }
    let mut left = 32_768;
    metadata_tree(&common, 0, &mut left)?;
    let objects = common.join("objects");
    // Git can write loose objects under any two-hex-digit fanout directory.
    for item in fs::read_dir(&objects).map_err(|_| unavailable())? {
        left = left.checked_sub(1).ok_or_else(unavailable)?;
        let item = item.map_err(|_| unavailable())?;
        if !item.file_type().is_ok_and(|kind| kind.is_dir()) {
            return Err(unavailable());
        }
    }
    if root == source {
        return Ok(common);
    }
    let admin = git::pointer(&marker, "gitdir: ")?;
    if admin.parent() != Some(common.join("worktrees").as_path())
        || git::pointer(&admin.join("commondir"), "")? != common
        || git::pointer(&admin.join("gitdir"), "")? != marker
    {
        return Err(unavailable());
    }
    metadata_tree(&admin, 0, &mut left)?;
    Ok(admin)
}

fn validate_config(root: &Path, deadline: Instant) -> Result<()> {
    if !git::repository(root, deadline)? {
        return Err(unavailable());
    }
    let keys = checked(
        command(root).args([
            "config",
            "--local",
            "--no-includes",
            "--name-only",
            "--list",
            "-z",
        ]),
        deadline,
    )?;
    for key in std::str::from_utf8(&keys)
        .map_err(|_| unavailable())?
        .split_terminator('\0')
    {
        let key = key.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "core.worktree"
                | "core.alternaterefscommand"
                | "core.sparsecheckout"
                | "core.splitindex"
                | "core.sharedrepository"
                | "extensions.worktreeconfig"
                | "extensions.partialclone"
                | "extensions.refstorage"
        ) || key.starts_with("diff.")
            && (key.ends_with(".command") || key.ends_with(".textconv"))
            || key.starts_with("remote.") && key.ends_with(".promisor")
        {
            return Err(Error::conflict(
                "unsupported_git_config",
                "Unsupported checkout configuration",
            ));
        }
    }
    Ok(())
}

fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains('\0')
        && path
            .split('/')
            .all(|c| !matches!(c, "" | "." | "..") && !c.eq_ignore_ascii_case(".git"))
}

fn feed(hash: &mut blake3::Hasher, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

// Retain a digest, never a second copy of all checkout bytes.
fn working_hash(content: &Option<Contents>) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    if let Some(data) = content {
        feed(&mut hash, data.mode.as_bytes());
        feed(&mut hash, &data.bytes);
    }
    hash.finalize()
}

fn oid(text: &str) -> Result<String> {
    if matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(text.to_owned())
    } else {
        Err(unavailable())
    }
}

fn output_oid(bytes: &[u8]) -> Result<String> {
    oid(std::str::from_utf8(bytes)
        .map_err(|_| unavailable())?
        .trim_end())
}

fn tips(root: &Path, deadline: Instant) -> Result<Vec<GitBranch>> {
    let raw = checked(
        command(root).args([
            "for-each-ref",
            "--sort=refname",
            "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)",
            "refs/heads/",
        ]),
        deadline,
    )?;
    let mut branches = vec![];
    for row in std::str::from_utf8(&raw)
        .map_err(|_| unavailable())?
        .lines()
    {
        let fields = row.split('\0').collect::<Vec<_>>();
        let [name, sha, "commit", ""] = fields.as_slice() else {
            return Err(unavailable());
        };
        branches.push(GitBranch {
            name: name
                .strip_prefix("refs/heads/")
                .ok_or_else(unavailable)?
                .to_owned(),
            head: oid(sha)?,
        });
    }
    Ok(branches)
}

fn staged(
    root: &Path,
    head: Option<&str>,
    tree: Option<&str>,
    deadline: Instant,
) -> Result<(String, bool)> {
    let mut diff = git::diff(root, false);
    diff.args([
        "--raw",
        "-z",
        "--patch",
        "--binary",
        "--full-index",
        "--submodule=short",
        "--ignore-submodules=none",
        "--no-relative",
        "-O/dev/null",
    ]);
    if tree.is_none() {
        diff.arg("--cached");
    }
    if let Some(head) = head {
        diff.arg(head);
    }
    if let Some(tree) = tree {
        diff.arg(tree);
    }
    let output = git::run(diff.arg("--"), PATCH_LIMIT * 2, deadline)?;
    if !output.truncated && !output.status.success() {
        return Err(unavailable());
    }
    if output.bytes.is_empty() {
        return Ok((String::new(), false));
    }
    // Check the NUL-delimited paths emitted by the *same* diff that provides
    // the patch. This also protects against an index swap after git.status.
    let Some(split) = output.bytes.windows(2).position(|s| s == [0, 0]) else {
        return Err(unavailable());
    };
    let mut fields = output.bytes[..split].split(|b| *b == 0);
    while let Some(header) = fields.next() {
        if !header.starts_with(b":") || Instant::now() >= deadline {
            return Err(unavailable());
        }
        let path = std::str::from_utf8(fields.next().ok_or_else(unavailable)?)
            .map_err(|_| unavailable())?;
        Checked::new(root, path)?;
    }
    let patch = &output.bytes[split + 2..];
    let bytes = &patch[..patch.len().min(PATCH_LIMIT)];
    let end = std::str::from_utf8(bytes).map_or_else(|e| e.valid_up_to(), str::len);
    Ok((
        String::from_utf8_lossy(&bytes[..end]).into_owned(),
        output.truncated || end != patch.len(),
    ))
}

fn status_entry(row: &str) -> Result<(GitFile, bool)> {
    let (xy, path, blocked) = if let Some(path) = row.strip_prefix("? ") {
        (".?", path.trim_end_matches('/'), path.ends_with('/'))
    } else {
        let count = match row.as_bytes().first() {
            Some(b'1') => 9,
            Some(b'u') => 11,
            _ => return Err(unavailable()),
        };
        let mut parts = row.splitn(count, ' ');
        let xy = parts.nth(1).ok_or_else(unavailable)?;
        let sub = parts.next().ok_or_else(unavailable)?;
        (
            xy,
            parts.nth(count - 4).ok_or_else(unavailable)?,
            count == 11 || sub != "N...",
        )
    };
    if !valid_path(path) || xy.len() != 2 || !xy.is_ascii() {
        return Err(unavailable());
    }
    let letter = |code: u8| (code != b'.').then(|| char::from(code).to_string());
    Ok((
        GitFile {
            path: path.to_owned(),
            index: letter(xy.as_bytes()[0]),
            worktree: letter(xy.as_bytes()[1]),
        },
        blocked,
    ))
}

fn open_checkout(
    call: &Call<'_>,
    project: &str,
    thread: Option<&str>,
    write: bool,
) -> Result<(PathBuf, PathBuf, Instant)> {
    let root = checkout::resolve(call, project, thread, write)?;
    let binding = call
        .db
        .local::<Binding>("binding", project)?
        .ok_or_else(Error::missing)?;
    let deadline = Instant::now() + Duration::from_secs(12);
    let admin = metadata(&root, Path::new(&binding.path))?;
    validate_config(&root, deadline)?;
    Ok((root, admin, deadline))
}

fn branches(root: &Path, deadline: Instant) -> Result<GitBranches> {
    let head = git::head(root, deadline)?;
    let branches = tips(root, deadline)?;
    let symbolic = git::run(
        command(root).args(["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]),
        4096,
        deadline,
    )?;
    let branch = match symbolic.status.code() {
        Some(0) if !symbolic.truncated => {
            let name = std::str::from_utf8(&symbolic.bytes)
                .map_err(|_| unavailable())?
                .trim_end()
                .strip_prefix("refs/heads/")
                .ok_or_else(unavailable)?;
            if branches.iter().find(|b| b.name == name).map(|b| &b.head) != head.as_ref() {
                return Err(stale());
            }
            Some(name.to_owned())
        }
        Some(1) if head.is_some() => None,
        _ => return Err(unavailable()),
    };
    Ok(GitBranches {
        branch,
        head,
        branches,
    })
}

struct Checkout {
    root: PathBuf,
    deadline: Instant,
    status: GitStatus,
    dirty: bool,
    working: BTreeMap<String, blake3::Hash>,
    branches: Vec<GitBranch>,
}

impl Checkout {
    fn inspect(
        call: &Call<'_>,
        project: &str,
        thread: Option<&str>,
        expected: Option<&str>,
    ) -> Result<Self> {
        let (root, admin, deadline) = open_checkout(call, project, thread, expected.is_some())?;
        let mut blocked = false;
        for name in [
            "MERGE_HEAD",
            "REBASE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_START",
            "rebase-apply",
            "rebase-merge",
            "sequencer",
            "index.lock",
            "HEAD.lock",
        ] {
            blocked |= exists(&admin.join(name))?;
        }
        let GitBranches {
            branch,
            head,
            branches,
        } = branches(&root, deadline)?;
        let raw = checked(
            command(&root).args([
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--ignore-submodules=dirty",
                "--",
            ]),
            deadline,
        )?;
        let mut hash = blake3::Hasher::new();
        feed(
            &mut hash,
            &serde_json::to_vec(&(
                project,
                thread,
                &root,
                crate::threads::identity(&root)?,
                crate::threads::identity(&admin)?,
                &head,
                &branch,
                &branches,
            ))?,
        );
        feed(&mut hash, &raw);
        let mut budget = CONTENT_LIMIT;
        let mut protected_index = false;
        let mut working = BTreeMap::new();
        let mut files = BTreeMap::<String, GitFile>::new();
        for (number, row) in std::str::from_utf8(&raw)
            .map_err(|_| unavailable())?
            .split_terminator('\0')
            .enumerate()
        {
            let (file, unsupported) = status_entry(row)?;
            blocked |= unsupported;
            if number >= 4096 || Instant::now() >= deadline {
                return Err(unavailable());
            }
            let Ok(entry) = Checked::new(&root, &file.path) else {
                protected_index |= file.index.is_some();
                continue;
            };
            if !blocked && file.worktree.is_some() {
                if entry.length() > budget {
                    blocked = true;
                } else {
                    let digest = working_hash(&entry.read(budget)?);
                    budget -= entry.length();
                    feed(&mut hash, digest.as_bytes());
                    working.insert(file.path.clone(), digest);
                }
            }
            // Git emits two records for a staged deletion with an untracked
            // replacement. Preserve both actions under a single literal path.
            if let Some(previous) = files.get_mut(&file.path) {
                if previous.index.as_deref() != Some("D") || file.worktree.as_deref() != Some("?") {
                    return Err(unavailable());
                }
                previous.worktree = file.worktree;
            } else {
                files.insert(file.path.clone(), file);
            }
        }
        // No partial review: even a protected deletion carries old text.
        // An operator must resolve an unsafe index outside the API.
        let (staged_patch, truncated) = if protected_index {
            blocked = true;
            (String::new(), true)
        } else {
            staged(&root, head.as_deref(), None, deadline)?
        };
        feed(&mut hash, staged_patch.as_bytes());
        feed(&mut hash, &[truncated.into(), blocked.into()]);
        let state = hash.finalize().to_hex().to_string();
        if let Some(expected) = expected {
            if blocked {
                return Err(Error::conflict(
                    "git_blocked",
                    "Resolve pending Git operations, conflicts or unsupported files locally",
                ));
            }
            if expected != state {
                return Err(stale());
            }
        }
        Ok(Self {
            root,
            deadline,
            branches,
            dirty: !raw.is_empty(),
            working,
            status: GitStatus {
                state,
                head,
                branch,
                files: files.into_values().collect(),
                staged_patch,
                truncated,
                blocked,
            },
        })
    }

    fn branch(&self, name: &str, create: bool) -> Result<()> {
        let invalid = || Error::invalid("Choose a valid local branch name");
        if name.is_empty()
            || name.len() > 240
            || name.starts_with('-')
            || name == "HEAD"
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_./".contains(c))
        {
            return Err(invalid());
        }
        checked(
            command(&self.root).args(["check-ref-format", "--branch", name]),
            self.deadline,
        )
        .map_err(|_| invalid())?;
        let present = self.branches.iter().any(|b| b.name == name);
        if create {
            if present {
                return Err(Error::conflict("branch_exists", "Branch already exists"));
            }
            let head = self.status.head.as_deref().ok_or_else(|| {
                Error::conflict("unborn_branch", "Create the initial commit first")
            })?;
            let reference = format!("refs/heads/{name}");
            checked(
                command(&self.root).args([
                    "update-ref",
                    "--no-deref",
                    &reference,
                    head,
                    &"0".repeat(head.len()),
                ]),
                self.deadline,
            )?;
        } else {
            if !present {
                return Err(invalid());
            }
            if self.dirty {
                return Err(Error::conflict(
                    "dirty_checkout",
                    "Switch branches only from a clean checkout",
                ));
            }
            checked(
                command(&self.root).args([
                    "switch",
                    "--quiet",
                    "--no-guess",
                    "--no-recurse-submodules",
                    "--no-overwrite-ignore",
                    "--",
                    name,
                ]),
                self.deadline,
            )
            .map_err(|_| {
                Error::conflict(
                    "switch_failed",
                    "Git could not switch without overwriting files or another worktree",
                )
            })?;
        }
        Ok(())
    }

    fn select(&self, paths: &[String], stage: bool) -> Result<()> {
        let mut selected = BTreeSet::new();
        if !(1..=128).contains(&paths.len())
            || paths.iter().map(String::len).sum::<usize>() > 64 * 1024
        {
            return Err(Error::invalid("Select 1 to 128 paths within 64 KiB"));
        }
        for path in paths {
            if !valid_path(path)
                || !selected.insert(path)
                || !self.status.files.iter().any(|f| {
                    f.path == *path
                        && if stage {
                            f.worktree.is_some()
                        } else {
                            f.index.is_some()
                        }
                })
                || Checked::new(&self.root, path).is_err()
            {
                return Err(Error::invalid("Select exact changed files from git.status"));
            }
        }
        if stage {
            return self.stage(paths);
        }
        let mut cmd = command(&self.root);
        if let Some(head) = &self.status.head {
            cmd.args(["restore", "--staged", &format!("--source={head}"), "--"]);
        } else {
            cmd.args(["update-index", "--force-remove", "--"]);
        }
        checked(cmd.args(paths), self.deadline)?;
        Ok(())
    }

    // Passing names to git add would reopen them and could recursively stage
    // unreviewed files if a selected path were replaced by a directory.
    fn stage(&self, paths: &[String]) -> Result<()> {
        let mut index = String::new();
        let mut entries = Vec::new();
        let mut budget = CONTENT_LIMIT;
        for path in paths {
            let checked = Checked::new(&self.root, path)?;
            let content = checked.read(budget)?;
            budget -= checked.length();
            if self.working.get(path) != Some(&working_hash(&content)) {
                return Err(stale());
            }
            let (mode, oid) = if let Some(content) = content {
                let mut cmd = command(&self.root);
                cmd.args(["hash-object", "-w", "--stdin"]);
                if content.mode != "120000" {
                    // Preserve Git's built-in attribute and EOL conversions.
                    cmd.arg(format!("--path={path}"));
                }
                let out = git::run_with_input(&mut cmd, 128, self.deadline, Some(&content.bytes))?;
                if !out.status.success() || out.truncated {
                    return Err(unavailable());
                }
                (content.mode, output_oid(&out.bytes)?)
            } else {
                let width = match &self.status.head {
                    Some(head) => head.len(),
                    None => output_oid(&git::checked(
                        command(&self.root).args(["hash-object", "--stdin"]),
                        self.deadline,
                    )?)?
                    .len(),
                };
                ("0", "0".repeat(width))
            };
            index.push_str(&format!("{mode} {oid}\t{path}\0"));
            entries.push(checked);
        }
        for entry in entries {
            entry.recheck()?;
        }
        let out = git::run_with_input(
            command(&self.root).args(["update-index", "-z", "--index-info"]),
            128,
            self.deadline,
            Some(index.as_bytes()),
        )?;
        if !out.status.success() || out.truncated {
            return Err(unavailable());
        }
        Ok(())
    }

    fn commit(&self, p: &GitCommit) -> Result<GitCommitted> {
        let snapshot = &self.status;
        if snapshot.truncated || snapshot.staged_patch.is_empty() {
            return Err(Error::conflict(
                "review_required",
                "Review a complete, nonempty staged patch first",
            ));
        }
        let identity = |s: &str| {
            !s.is_empty()
                && s.len() <= 254
                && s.trim() == s
                && !s.contains(['<', '>'])
                && !s.chars().any(char::is_control)
        };
        if !identity(&p.author_name)
            || !identity(&p.author_email)
            || !p
                .author_email
                .split_once('@')
                .is_some_and(|(user, domain)| {
                    !user.is_empty() && !domain.is_empty() && !domain.contains('@')
                })
            || p.author_email.chars().any(char::is_whitespace)
            || p.message.trim().is_empty()
            || p.message.len() > 16 * 1024
            || p.message.contains('\0')
        {
            return Err(Error::invalid(
                "Provide a name, email and nonempty commit message within 16 KiB",
            ));
        }

        // Seal the tree before creating the commit. Even an index replacement
        // between inspection and write-tree must not add an unreviewed change.
        let tree = output_oid(&checked(
            command(&self.root).arg("write-tree"),
            self.deadline,
        )?)?;
        let base = match &snapshot.head {
            Some(head) => head.clone(),
            None => output_oid(&checked(command(&self.root).arg("mktree"), self.deadline)?)?,
        };
        let (patch, truncated) = staged(&self.root, Some(&base), Some(&tree), self.deadline)?;
        if truncated || patch != snapshot.staged_patch {
            return Err(stale());
        }
        let unsigned = || {
            let mut cmd = command(&self.root);
            cmd.env("GIT_AUTHOR_NAME", &p.author_name)
                .env("GIT_AUTHOR_EMAIL", &p.author_email)
                .env("GIT_COMMITTER_NAME", &p.author_name)
                .env("GIT_COMMITTER_EMAIL", &p.author_email);
            cmd
        };
        let mut cmd = unsigned();
        cmd.args(["commit-tree", "--no-gpg-sign", &tree]);
        if let Some(parent) = &snapshot.head {
            cmd.args(["-p", parent]);
        }
        // Keep the message out of argv and never invoke an editor or a signer.
        let mut message = p.message.clone();
        if !message.ends_with('\n') {
            message.push('\n');
        }
        let output = git::run_with_input(
            cmd.args(["-F", "-"]),
            128,
            self.deadline,
            Some(message.as_bytes()),
        )?;
        if output.truncated || !output.status.success() {
            return Err(unavailable());
        }
        let commit = output_oid(&output.bytes)?;
        let reference = snapshot
            .branch
            .as_ref()
            .map_or_else(|| "HEAD".to_owned(), |name| format!("refs/heads/{name}"));
        let expected = snapshot
            .head
            .clone()
            .unwrap_or_else(|| "0".repeat(commit.len()));
        checked(
            unsigned().args([
                "update-ref",
                "--no-deref",
                "-m",
                "Lil Code commit",
                &reference,
                &commit,
                &expected,
            ]),
            self.deadline,
        )
        .map_err(|_| stale())?;
        Ok(GitCommitted { commit })
    }
}

impl Call<'_> {
    pub(crate) fn git_status(&self, p: GitQuery) -> Result<GitStatus> {
        Ok(Checkout::inspect(self, &p.project_id, p.thread_id.as_deref(), None)?.status)
    }

    pub(crate) fn git_branches(&self, p: GitQuery) -> Result<GitBranches> {
        let (root, _, deadline) =
            open_checkout(self, &p.project_id, p.thread_id.as_deref(), false)?;
        branches(&root, deadline)
    }

    fn git_write(
        &mut self,
        project: &str,
        thread: Option<&str>,
        expected: &str,
    ) -> Result<Checkout> {
        let checkout = Checkout::inspect(self, project, thread, Some(expected))?;
        self.changed = Some(Change::Project(project.to_owned()));
        Ok(checkout)
    }

    pub(crate) fn git_create(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .branch(&p.name, true)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_switch(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .branch(&p.name, false)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_stage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .select(&p.paths, true)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_unstage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .select(&p.paths, false)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_commit(&mut self, p: GitCommit) -> Result<GitCommitted> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .commit(&p)
    }
}
