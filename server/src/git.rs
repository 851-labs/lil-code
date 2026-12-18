//! Local Git operations on trusted, explicitly registered checkout roots.
//! These calls block. Run them on the blocking pool, never the HTTP executor.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::{
    ffi::OsStrExt,
    fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    process::CommandExt,
};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use lil_code_protocol::FileChange;
use zeroize::Zeroizing;

use crate::error::{Error, Result};
use crate::protection::Checked;

const MAX_FILES: usize = 128;
const MAX_LIST: usize = 512 * 1024;
const MAX_PATCH: usize = 96 * 1024;
const MAX_REVIEW: usize = 512 * 1024;
const MAX_INPUT: u64 = 8 * 1024 * 1024;

pub(crate) fn unavailable() -> Error {
    Error::conflict("git_unavailable", "Could not inspect this checkout safely")
}

// Deliberately do not inherit a caller's Git directory, index, credential
// helpers, environment rewrites, askpass program, user config or pager.
pub(crate) fn git(dir: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/git");
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .args(["--no-pager", "--no-replace-objects"]);
    for setting in [
        "core.hooksPath=/dev/null",
        "core.fsmonitor=false",
        "core.attributesFile=/dev/null",
        "core.excludesFile=/dev/null",
        "credential.helper=",
        "gc.auto=0",
        "maintenance.auto=false",
        "submodule.recurse=false",
        "core.quotePath=true",
        "core.bigFileThreshold=8m",
        "hook.post-checkout.enabled=false",
        "hook.post-index-change.enabled=false",
        "hook.reference-transaction.enabled=false",
    ] {
        cmd.args(["-c", setting]);
    }
    cmd
}

pub(crate) struct Output {
    pub(crate) status: ExitStatus,
    pub(crate) bytes: Vec<u8>,
    pub(crate) truncated: bool,
}

// Pipe instead of Command::output so even a giant patch cannot exhaust the
// server. Stop the whole command group if a checkout or filesystem stalls.
pub(crate) fn run(cmd: &mut Command, limit: usize, deadline: Instant) -> Result<Output> {
    run_with_input(cmd, limit, deadline, None)
}

pub(crate) fn run_with_input(
    cmd: &mut Command,
    limit: usize,
    deadline: Instant,
    input: Option<&[u8]>,
) -> Result<Output> {
    let input = input.map(|b| Zeroizing::new(b.to_vec()));
    if Instant::now() >= deadline {
        return Err(unavailable());
    }
    let mut child = cmd
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| unavailable())?;
    let stdout = child.stdout.take().ok_or_else(unavailable)?;
    let stdin = child.stdin.take();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new().spawn(move || {
        let transfer = || -> std::io::Result<Vec<u8>> {
            if let (Some(mut stdin), Some(data)) = (stdin, input) {
                stdin.write_all(&data)?;
            }
            let mut bytes = Vec::new();
            stdout.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            Ok(bytes)
        };
        let _ = tx.send(transfer());
    });
    let bytes = match reader.ok().and_then(|_| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()
    }) {
        Some(Ok(b)) => b,
        _ => {
            let _ = stop(&mut child);
            return Err(unavailable());
        }
    };
    let truncated = bytes.len() > limit;
    let status = loop {
        if truncated {
            break stop(&mut child)?;
        }
        if let Some(status) = child.try_wait().map_err(|_| unavailable())? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = stop(&mut child);
            return Err(unavailable());
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    Ok(Output {
        status,
        bytes,
        truncated,
    })
}

fn stop(child: &mut Child) -> Result<ExitStatus> {
    // SAFETY: this is our unreaped child's own process group. The
    // group ID cannot be reused until the child has been reaped.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    child.wait().map_err(|_| unavailable())
}

pub(crate) fn checked(cmd: &mut Command, deadline: Instant) -> Result<Vec<u8>> {
    let out = run(cmd, MAX_LIST, deadline)?;
    if out.truncated || !out.status.success() {
        return Err(unavailable());
    }
    Ok(out.bytes)
}

pub(crate) fn pointer(path: &Path, prefix: &str) -> Result<std::path::PathBuf> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| unavailable())?;
    let meta = f.metadata().map_err(|_| unavailable())?;
    if !meta.is_file() || meta.len() > 8192 {
        return Err(unavailable());
    }
    let mut text = String::new();
    f.take(8193)
        .read_to_string(&mut text)
        .map_err(|_| unavailable())?;
    let target = text
        .strip_prefix(prefix)
        .ok_or_else(unavailable)?
        .trim_end_matches(['\r', '\n']);
    path.parent()
        .ok_or_else(unavailable)?
        .join(target)
        .canonicalize()
        .map_err(|_| unavailable())
}

// Avoid repository discovery above the registered folder. A .git file is
// normal for a linked worktree. Never follow a .git symlink.
pub(crate) fn repository(root: &Path, deadline: Instant) -> Result<bool> {
    match root.join(".git").symlink_metadata() {
        Ok(m) if m.is_dir() => {}
        Ok(m) if m.is_file() => {
            // A linked worktree's admin directory points back to exactly
            // this .git file. Don't run a diff against a foreign repository.
            let file = root.join(".git");
            let admin = pointer(&file, "gitdir: ")?;
            if pointer(&admin.join("gitdir"), "")? != file {
                return Err(unavailable());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound && root.is_dir() => return Ok(false),
        _ => return Err(unavailable()),
    }
    let keys = checked(
        git(root).args(["config", "--no-includes", "--name-only", "--list", "-z"]),
        deadline,
    )?;
    for key in keys.split(|&b| b == 0) {
        let key = key.to_ascii_lowercase();
        if (key.starts_with(b"hook.") && key.ends_with(b".command"))
            || key.starts_with(b"filter.")
            || key.starts_with(b"include.")
            || key.starts_with(b"includeif.")
        {
            return Err(Error::conflict(
                "unsupported_git_config",
                "Checkout uses configured hook commands, custom filters or config includes",
            ));
        }
    }
    let top = checked(git(root).args(["rev-parse", "--show-toplevel"]), deadline)?;
    if top.strip_suffix(b"\n") != Some(root.as_os_str().as_bytes()) {
        return Err(unavailable());
    }
    Ok(true)
}

fn resolve(root: &Path, base: &str, deadline: Instant) -> Result<String> {
    let bad = || Error::invalid("Base must name an existing local commit or ref");
    if base.is_empty()
        || base.len() > 1024
        || base.starts_with('-')
        || base.contains("..")
        || !base
            .chars()
            .all(|c| c.is_alphanumeric() || "-_./".contains(c))
    {
        return Err(bad());
    }
    let rev = format!("{base}^{{commit}}");
    let out = checked(
        git(root).args(["rev-parse", "--verify", "--end-of-options", &rev]),
        deadline,
    )
    .map_err(|_| bad())?;
    let hash = std::str::from_utf8(&out).map_err(|_| bad())?.trim_end();
    if !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    Ok(hash.to_owned())
}

/// Resolve the revision once. A concurrent branch update cannot change the
/// commit passed to worktree add. Never overwrite or remove an existing tree.
pub fn prepare(root: &Path, destination: &Path, base: &str) -> Result<String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    let root = root.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Err(Error::invalid("New Worktree requires a Git root"));
    }
    let sha = resolve(&root, base, deadline)?;
    let parent = destination.parent().ok_or_else(unavailable)?;
    if !destination.is_absolute()
        || destination.starts_with(&root)
        || destination
            .components()
            .any(|c| c == Component::ParentDir || c.as_os_str() == ".git")
    {
        return Err(Error::invalid(
            "Choose an absolute worktree path outside the project",
        ));
    }
    let existing = parent
        .ancestors()
        .find(|dir| dir.exists())
        .ok_or_else(unavailable)?;
    if existing
        .canonicalize()
        .map_err(|_| unavailable())?
        .starts_with(&root)
    {
        return Err(Error::invalid("Worktree destination is inside the project"));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
        .map_err(|_| unavailable())?;
    if parent
        .canonicalize()
        .map_err(|_| unavailable())?
        .starts_with(&root)
    {
        return Err(Error::invalid("Worktree destination is inside the project"));
    }
    fs::DirBuilder::new()
        .mode(0o700)
        .create(destination)
        .map_err(|_| {
            Error::conflict(
                "worktree_unavailable",
                "Worktree path already exists or is inaccessible",
            )
        })?;
    let result = checked(
        git(&root)
            .args(["worktree", "add", "--quiet", "--detach", "--"])
            .arg(destination)
            .arg(&sha),
        deadline,
    );
    if result.is_err() {
        // Only the empty directory we just reserved can be removed here.
        let _ = fs::remove_dir(destination);
        return Err(Error::conflict(
            "worktree_failed",
            "Git could not prepare the worktree",
        ));
    }
    Ok(sha)
}

pub(crate) fn diff(root: &Path, untracked: bool) -> Command {
    let mut cmd = git(root);
    cmd.arg("diff");
    if untracked {
        cmd.arg("--no-index");
    }
    cmd.args([
        "--no-renames",
        "--no-color",
        "--no-textconv",
        "--no-ext-diff",
        "--ignore-submodules=all",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ]);
    cmd
}

fn names(data: &[u8]) -> impl Iterator<Item = Result<&str>> {
    data.split(|&b| b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| std::str::from_utf8(s).map_err(|_| Error::invalid("Git paths must be UTF-8")))
}

pub(crate) fn head(root: &Path, deadline: Instant) -> Result<Option<String>> {
    if let Ok(hash) = resolve(root, "HEAD", deadline) {
        return Ok(Some(hash));
    }
    // Empty repositories have an unborn branch. A damaged or missing object
    // in an existing repository is an error, not a license to diff from zero.
    let branch = checked(
        git(root).args(["symbolic-ref", "--quiet", "HEAD"]),
        deadline,
    )?;
    let name = std::str::from_utf8(&branch)
        .map_err(|_| unavailable())?
        .trim_end();
    if !name.starts_with("refs/heads/") {
        return Err(unavailable());
    }
    let status = run(
        git(root).args(["show-ref", "--verify", "--quiet", "--", name]),
        0,
        deadline,
    )?
    .status;
    if status.code() != Some(1) {
        return Err(unavailable());
    }
    Ok(None)
}

fn paths_in_checkout(
    root: &Path,
    head: Option<&str>,
    deadline: Instant,
) -> Result<BTreeMap<String, &'static str>> {
    let mut paths = BTreeMap::new();
    if let Some(hash) = head {
        let raw = checked(
            diff(root, false).args(["--name-status", "-z", hash, "--"]),
            deadline,
        )?;
        let mut fields = names(&raw);
        while let Some(code) = fields.next() {
            let status = match code? {
                "A" => "added",
                "D" => "deleted",
                "T" => "typeChanged",
                "U" => "conflicted",
                "M" => "modified",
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
                paths.insert(path.to_owned(), "added");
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
                if *status == "deleted" {
                    *status = "replaced";
                }
            })
            .or_insert("untracked");
    }
    Ok(paths)
}

fn patch(
    root: &Path,
    path: &str,
    head: Option<&str>,
    status: &str,
    budget: usize,
    deadline: Instant,
) -> Result<(String, bool)> {
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(unavailable());
    }
    let full = root.join(rel);
    if status != "deleted" {
        // Do not let no-index descend into nested checkouts, follow a
        // symlinked directory or open a special file. Git reads a final
        // symlink as its link text, never as the contents of its target.
        let parent = full.parent().ok_or_else(unavailable)?;
        if parent.canonicalize().ok().as_deref() != Some(parent) {
            return Ok((String::new(), true));
        }
        let Ok(meta) = full.symlink_metadata() else {
            return Ok((String::new(), true));
        };
        if !(meta.is_symlink() || meta.is_file()) || meta.len() > MAX_INPUT {
            return Ok((String::new(), true));
        }
    }
    let no_index = status == "untracked" || head.is_none();
    let mut cmd = diff(root, no_index);
    if no_index {
        // The no-index form treats a bare "-" as standard input.
        cmd.args(["--", "/dev/null", if path == "-" { "./-" } else { path }]);
    } else {
        cmd.args([head.ok_or_else(unavailable)?, "--", path]);
    }
    let limit = MAX_PATCH.min(budget);
    let out = run(&mut cmd, limit, deadline)?;
    if !out.truncated && !(out.status.success() || no_index && out.status.code() == Some(1)) {
        return Err(unavailable());
    }
    let raw = &out.bytes[..limit.min(out.bytes.len())];
    match std::str::from_utf8(raw) {
        Ok(s) => Ok((s.to_owned(), out.truncated)),
        Err(e) => Ok((
            String::from_utf8_lossy(&raw[..e.valid_up_to()]).into_owned(),
            true,
        )),
    }
}

/// Per-turn memory only. Never serialize or log this snapshot. Up to
/// MAX_REVIEW bytes of prior working content, zeroized on drop, plus
/// bounded metadata for up to 4096 changed paths.
pub struct Baseline(Option<Checkout>);

struct Checkout {
    root: PathBuf,
    head: Option<String>,
    dirty: BTreeMap<String, Fingerprint>,
}

pub struct Changes {
    pub files: Vec<FileChange>,
    pub omitted: bool,
    /// Subset of files that were already dirty and changed again during this turn.
    pub preexisting: Vec<String>,
}

#[derive(PartialEq)]
enum Fingerprint {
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

/// Take fingerprints before imposing any review limits. A truncated list
/// must never promote a pre-existing dirty path into a new file.
pub fn baseline(folder: &Path) -> Result<Baseline> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let root = folder.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Ok(Baseline(None));
    }
    let head = head(&root, deadline)?;
    let paths = paths_in_checkout(&root, head.as_deref(), deadline)?;
    if paths.len() > 4096 {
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

fn file_change(
    root: &Path,
    path: String,
    status: &str,
    head: Option<&str>,
    budget: usize,
    deadline: Instant,
) -> Result<FileChange> {
    let change = if status == "replaced" {
        let limit = budget.min(MAX_PATCH);
        let (mut text, mut truncated) = patch(root, &path, head, "deleted", limit, deadline)?;
        if !truncated {
            let (added, cut) = patch(root, &path, None, "untracked", limit - text.len(), deadline)?;
            text.push_str(&added);
            truncated = cut;
        }
        FileChange {
            path,
            status: "modified".into(),
            patch: text,
            truncated,
        }
    } else {
        let (patch, truncated) = patch(root, &path, head, status, budget, deadline)?;
        FileChange {
            path,
            status: status.into(),
            patch,
            truncated,
        }
    };
    Ok(change)
}

// Produce only the hunks between the pre-turn bytes and the current
// file. Git reads the old bytes from stdin. Neither staging nor a temp file
// is needed. Never fall back to an unrelated HEAD-relative patch.
fn relative_patch(
    root: &Path,
    path: &str,
    old: &Fingerprint,
    status: &str,
    budget: usize,
    deadline: Instant,
) -> Result<(String, bool)> {
    let Fingerprint::Content(bytes, _) = old else {
        return Ok((String::new(), true));
    };
    if status != "modified" || path.chars().any(char::is_control) || bytes.contains(&0) {
        return Ok((String::new(), true));
    }
    let full = root.join(path);
    if !full
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_INPUT)
    {
        return Ok((String::new(), true));
    }
    let limit = MAX_PATCH.min(budget);
    let mut cmd = diff(root, true);
    cmd.args([
        "--unified=0",
        "--inter-hunk-context=0",
        "--",
        "-",
        if path == "-" { "./-" } else { path },
    ]);
    let out = run_with_input(&mut cmd, limit, deadline, Some(bytes))?;
    if !out.truncated && out.status.code() != Some(1) {
        return Ok((String::new(), true));
    }
    // Replace the stdin pseudo-path with the actual filename. Git alone
    // computes hunks, including line numbers and missing-final-newline marks.
    let Ok(raw) = std::str::from_utf8(&out.bytes) else {
        return Ok((String::new(), true));
    };
    let Some((_, hunks)) = raw.split_once("\n@@ ") else {
        return Ok((String::new(), true));
    };
    // Even -U0 can copy an earlier line into a hunk's optional
    // function heading. Keep only the line ranges in each heading.
    let mut patch = format!("--- a/{path}\n+++ b/{path}\n");
    for line in format!("@@ {hunks}").split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let Some((range, _)) = rest.split_once(" @@") else {
                return Ok((String::new(), true));
            };
            patch.push_str("@@ ");
            patch.push_str(range);
            patch.push_str(" @@\n");
        } else {
            patch.push_str(line);
        }
    }
    let truncated = out.truncated || patch.len() > limit;
    patch.truncate(patch.floor_char_boundary(limit.min(patch.len())));
    Ok((patch, truncated))
}

/// A missing repository or changed HEAD makes review unavailable. Already
/// dirty paths that changed again appear in preexisting. Their patches use
/// the turn-start bytes where safe, or are empty with truncated=true.
pub fn changes(folder: &Path, before: &Baseline) -> Result<Option<Changes>> {
    let Some(prior) = &before.0 else {
        return Ok(None);
    };
    let deadline = Instant::now() + Duration::from_secs(15);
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
            (_, Fingerprint::Absent) => "deleted",
            (Fingerprint::Absent, _) => "added",
            _ => "modified",
        };
        paths.insert(path.clone(), status);
    }
    // A new protected filename should not discard unrelated, verified
    // file restores. Never inspect its contents or publish its name.
    // Structural alias failures still withhold the entire review.
    let count = paths.len();
    paths.retain(|path, _| !crate::protection::sensitive(path));
    let omitted = count != paths.len();
    if omitted && paths.is_empty() {
        return Ok(None);
    }
    let mut changes = render(&root, prior.head.as_deref(), paths, &prior.dirty, deadline)?;
    changes.omitted = omitted;
    Ok(Some(changes))
}

fn render(
    root: &Path,
    head: Option<&str>,
    paths: BTreeMap<String, &'static str>,
    dirty: &BTreeMap<String, Fingerprint>,
    deadline: Instant,
) -> Result<Changes> {
    let mut result: Vec<FileChange> = vec![];
    let mut preexisting = vec![];
    let mut budget = MAX_REVIEW - 32; // both arrays and their field names
    for (path, status) in paths {
        if result.len() >= MAX_FILES || budget < 1024 || Instant::now() >= deadline {
            if let Some(last) = result.last_mut() {
                last.truncated = true;
            }
            break;
        }
        let checked = Checked::new(root, &path)?;
        let previous_size = if dirty.contains_key(&path) {
            serde_json::to_vec(&path)?.len() + 1
        } else {
            0
        };
        let mut change = if let Some(old) = dirty.get(&path) {
            let (patch, truncated) = relative_patch(root, &path, old, status, budget, deadline)?;
            FileChange {
                path: path.clone(),
                status: status.into(),
                patch,
                truncated,
            }
        } else {
            file_change(root, path.clone(), status, head, budget, deadline)?
        };
        checked.recheck()?;
        let mut size = serde_json::to_vec(&change)?.len() + 1 + previous_size;
        while size > budget && !change.patch.is_empty() {
            change
                .patch
                .truncate(change.patch.floor_char_boundary(change.patch.len() / 2));
            change.truncated = true;
            size = serde_json::to_vec(&change)?.len() + 1 + previous_size;
        }
        if size > budget {
            if let Some(last) = result.last_mut() {
                last.truncated = true;
            }
            break;
        }
        budget -= size;
        if previous_size > 0 {
            preexisting.push(change.path.clone());
        }
        result.push(change);
    }
    Ok(Changes {
        files: result,
        omitted: false,
        preexisting,
    })
}

// Full HEAD comparison only for isolated fixture tests.
#[cfg(test)]
fn capture(folder: &Path) -> Result<Vec<FileChange>> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let root = folder.canonicalize().map_err(|_| unavailable())?;
    if !repository(&root, deadline)? {
        return Ok(vec![]);
    }
    let head = head(&root, deadline)?;
    let paths = paths_in_checkout(&root, head.as_deref(), deadline)?;
    Ok(render(&root, head.as_deref(), paths, &BTreeMap::new(), deadline)?.files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::TempDir;

    fn local(root: &Path, args: &[&str]) -> Vec<u8> {
        checked(
            git(root).args(args),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap()
    }
    fn repo() -> TempDir {
        let root = tempfile::tempdir().unwrap();
        local(root.path(), &["init", "-q", "--initial-branch=main"]);
        // Import an entirely synthetic history. Never use the caller's Git
        // identity, repository, templates or existing commits.
        let mut child = git(root.path())
            .args(["fast-import", "--quiet", "--done"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let data = concat!(
            "commit refs/heads/main\n",
            "committer Fixture <fixture@example.invalid> 1000000000 +0000\n",
            "data 5\nbase\n",
            "M 100644 inline tracked.txt\ndata 5\nbase\n",
            "M 100644 inline old.txt\ndata 5\ngone\n",
            "M 100644 inline .gitignore\ndata 8\nignored\n\ndone\n"
        );
        child
            .stdin
            .take()
            .unwrap()
            .write_all(data.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        local(root.path(), &["reset", "--hard", "-q", "HEAD"]);
        root
    }

    #[test]
    fn local_and_isolated_views_preserve_user_edits_and_skip_hooks() {
        let main = repo();
        let root = main.path();
        let out = tempfile::tempdir().unwrap();
        let destination = out.path().join("branches/first task");
        let sentinel = out.path().join("hook-fired");
        let hook = root.join(".git/hooks/post-checkout");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(
            &hook,
            format!("#!/bin/sh\ntouch '{}'\n", sentinel.display()),
        )
        .unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("tracked.txt"), "local only").unwrap();
        let sha = prepare(root, &destination, "main").unwrap();
        assert_eq!(
            sha.as_bytes(),
            local(root, &["rev-parse", "main"]).trim_ascii()
        );
        assert_eq!(
            sha.as_bytes(),
            local(&destination, &["rev-parse", "HEAD"]).trim_ascii()
        );
        assert_eq!(
            local(&destination, &["rev-parse", "--abbrev-ref", "HEAD"]),
            b"HEAD\n"
        );
        assert!(!sentinel.exists());
        assert_eq!(
            fs::read_to_string(root.join("tracked.txt")).unwrap(),
            "local only"
        );
        assert_eq!(
            fs::read_to_string(destination.join("tracked.txt")).unwrap(),
            "base\n"
        );
        assert!(capture(&destination).unwrap().is_empty());
        fs::write(destination.join("tracked.txt"), "isolated").unwrap();
        assert!(
            capture(&destination).unwrap()[0]
                .patch
                .contains("+isolated")
        );
        assert!(prepare(root, &destination, "HEAD").is_err());
        assert_eq!(
            fs::read_to_string(destination.join("tracked.txt")).unwrap(),
            "isolated"
        );
    }

    #[test]
    fn refuses_unsafe_refs_and_custom_filters_without_fallback() {
        let repo = repo();
        let root = repo.path();
        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("worktree");
        for rev in [
            "",
            "--help",
            "main:tracked.txt",
            "@{upstream}",
            "main..missing",
            "no-such-branch",
            "main\n--force",
        ] {
            assert!(prepare(root, &target, rev).is_err());
            assert!(!target.exists());
        }
        assert!(prepare(root, &root.join("unsafe"), "main").is_err());
        local(root, &["config", "filter.sample.smudge", "false"]);
        assert_eq!(capture(root).err().unwrap().1, "unsupported_git_config");
        assert_eq!(
            prepare(root, &target, "main").unwrap_err().1,
            "unsupported_git_config"
        );
        assert!(!target.exists());
    }

    #[test]
    fn refuses_configured_hooks_and_includes_before_checkout() {
        let main = repo();
        let root = main.path();
        let out = tempfile::tempdir().unwrap();
        let path = out.path().join("task");
        local(root, &["config", "hook.sample.command", "false"]);
        local(root, &["config", "hook.sample.event", "post-checkout"]);
        assert_eq!(
            prepare(root, &path, "HEAD").unwrap_err().1,
            "unsupported_git_config"
        );
        local(root, &["config", "--remove-section", "hook.sample"]);
        local(root, &["config", "include.path", "ignored-config"]);
        assert_eq!(
            prepare(root, &path, "HEAD").unwrap_err().1,
            "unsupported_git_config"
        );
        assert!(!path.exists());
    }

    #[test]
    fn review_combines_index_and_worktree_without_staging_or_running_tools() {
        let main = repo();
        let root = main.path();
        local(root, &["config", "diff.external", "false"]);
        local(root, &["config", "core.fsmonitor", "false"]);
        local(root, &["config", "diff.sample.textconv", "false"]);
        fs::write(
            root.join(".git/info/attributes"),
            "tracked.txt diff=sample\n",
        )
        .unwrap();
        fs::write(root.join("tracked.txt"), "staged\n").unwrap();
        fs::write(root.join("new file"), "new\n").unwrap();
        local(root, &["add", "--", "tracked.txt", "new file"]);
        let staged = local(root, &["ls-files", "--stage"]);
        fs::write(root.join("tracked.txt"), "working\n").unwrap();
        fs::remove_file(root.join("old.txt")).unwrap();
        fs::write(root.join("ignored"), "skip\n").unwrap();
        fs::write(root.join("--quiet"), "safe\n").unwrap();
        fs::write(root.join(":(glob)*"), "literal\n").unwrap();
        fs::write(root.join("binary.bin"), b"a\0b\0c").unwrap();
        let changes = capture(root).unwrap();
        assert_eq!(changes.len(), 6);
        let file = |name: &str| changes.iter().find(|f| f.path == name).unwrap();
        assert_eq!(file("tracked.txt").status, "modified");
        assert!(file("tracked.txt").patch.contains("-base\n+working"));
        assert_eq!(file("old.txt").status, "deleted");
        assert_eq!(file("new file").status, "added");
        assert_eq!(file("--quiet").status, "untracked");
        assert!(file("--quiet").patch.contains("+safe"));
        assert!(file(":(glob)*").patch.contains("+literal"));
        assert!(file("binary.bin").patch.contains("Binary files"));
        assert_eq!(local(root, &["ls-files", "--stage"]), staged);
    }

    #[test]
    fn honours_checkout_boundaries_and_bounds_large_text() {
        let main = repo();
        let root = main.path();
        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("outside");
        fs::write(&outside, "DO NOT READ").unwrap();
        symlink(&outside, root.join("link")).unwrap();
        fs::write(root.join("large"), vec![b'x'; MAX_PATCH * 2]).unwrap();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        assert!(capture(&sub).unwrap().is_empty());
        let changes = capture(root).unwrap();
        let large = changes.iter().find(|f| f.path == "large").unwrap();
        assert!(large.truncated);
        assert!(large.patch.len() <= MAX_PATCH);
        let link = changes.iter().find(|f| f.path == "link").unwrap();
        assert!(link.patch.contains("outside"));
        assert!(!link.patch.contains("DO NOT READ"));
        assert!(serde_json::to_vec(&changes).unwrap().len() < MAX_REVIEW);
    }

    #[test]
    fn unborn_head_includes_staged_and_untracked() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        local(root, &["init", "-q", "--initial-branch=main"]);
        fs::write(root.join("a"), "index\n").unwrap();
        local(root, &["add", "a"]);
        fs::write(root.join("b"), "new\n").unwrap();
        let changes = capture(root).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].status, "added");
        assert!(changes[0].patch.contains("+index"));
        assert_eq!(changes[1].status, "untracked");
    }

    #[test]
    fn staged_delete_and_untracked_replacement_share_one_entry() {
        let main = repo();
        let root = main.path();
        local(root, &["rm", "--cached", "tracked.txt"]);
        fs::write(root.join("tracked.txt"), "replacement\n").unwrap();
        fs::write(root.join("-"), "dash\n").unwrap();
        let changes = capture(root).unwrap();
        assert_eq!(changes.len(), 2);
        assert!(changes[0].patch.contains("+dash"));
        assert_eq!(changes[1].status, "modified");
        assert!(changes[1].patch.contains("-base"));
        assert!(changes[1].patch.contains("+replacement"));
    }

    #[test]
    fn reject_foreign_repository_pointer() {
        let main = repo();
        let foreign = tempfile::tempdir().unwrap();
        fs::write(
            foreign.path().join(".git"),
            format!("gitdir: {}\n", main.path().join(".git").display()),
        )
        .unwrap();
        assert!(capture(foreign.path()).is_err());
    }

    #[test]
    fn bounds_escaped_review_size() {
        let main = repo();
        for i in 0..8 {
            fs::write(main.path().join(i.to_string()), vec![b'\t'; MAX_PATCH]).unwrap();
        }
        let changes = capture(main.path()).unwrap();
        assert!(changes.last().unwrap().truncated);
        assert!(serde_json::to_vec(&changes).unwrap().len() <= MAX_REVIEW);
    }

    #[test]
    fn before_and_after_drop_unrelated_changes_and_mark_earlier_edits() {
        let main = repo();
        let root = main.path();
        fs::write(
            root.join("tracked.txt"),
            "prior unrelated line\nfirst edit\n",
        )
        .unwrap();
        fs::write(root.join("old.txt"), "unrelated staged work\n").unwrap();
        local(root, &["add", "old.txt"]);
        fs::write(root.join("other"), "private untracked\n").unwrap();
        let baseline = baseline(root).unwrap();
        let untouched = changes(root, &baseline).unwrap().unwrap();
        assert!(untouched.files.is_empty());
        assert!(untouched.preexisting.is_empty());
        fs::write(root.join("tracked.txt"), "prior unrelated line\nnew edit\n").unwrap();
        fs::write(root.join("new"), "new file\n").unwrap();
        let review = changes(root, &baseline).unwrap().unwrap();
        assert_eq!(review.files.len(), 2);
        assert_eq!(review.preexisting, ["tracked.txt"]);
        assert!(review.files[0].patch.contains("+new file"));
        let file = &review.files[1];
        assert_eq!(file.path, "tracked.txt");
        assert!(!file.truncated);
        assert!(
            file.patch.contains("-first edit\n+new edit"),
            "{}",
            file.patch
        );
        assert!(!file.patch.contains("prior unrelated line"));
        assert!(!file.patch.contains("-base"));
    }

    #[test]
    fn unavailable_is_distinct_from_clean() {
        let plain = tempfile::tempdir().unwrap();
        assert!(
            changes(plain.path(), &baseline(plain.path()).unwrap())
                .unwrap()
                .is_none()
        );
        let main = repo();
        let start = baseline(main.path()).unwrap();
        assert!(
            changes(main.path(), &start)
                .unwrap()
                .unwrap()
                .files
                .is_empty()
        );
        assert!(changes(plain.path(), &start).unwrap().is_none());
    }

    #[test]
    fn dirty_files_outside_budget_cannot_become_new_patches() {
        let main = repo();
        let root = main.path();
        for i in 0..MAX_FILES + 2 {
            fs::write(root.join(format!("existing-{i:03}")), b"other").unwrap();
        }
        fs::write(root.join("preexisting-big"), vec![b'Z'; MAX_PATCH + 1]).unwrap();
        let start = baseline(root).unwrap();
        fs::write(root.join("preexisting-big"), "different").unwrap();
        fs::write(root.join("z-created"), "created").unwrap();
        let after = changes(root, &start).unwrap().unwrap();
        assert_eq!(after.preexisting, ["preexisting-big"]);
        assert_eq!(after.files.len(), 2);
        assert_eq!(after.files[0].patch, "");
        assert!(after.files[0].truncated);
        assert_eq!(after.files[1].path, "z-created");
    }

    #[test]
    fn review_sees_a_revert_and_a_deleted_untracked_file_without_copying_prior_text() {
        let main = repo();
        let root = main.path();
        fs::write(root.join("temporary"), "prior temporary text").unwrap();
        fs::write(root.join("tracked.txt"), "earlier\n").unwrap();
        let start = baseline(root).unwrap();
        fs::remove_file(root.join("temporary")).unwrap();
        fs::write(root.join("tracked.txt"), "base\n").unwrap();
        let after = changes(root, &start).unwrap().unwrap();
        assert_eq!(after.preexisting, ["temporary", "tracked.txt"]);
        assert_eq!(after.files[0].status, "deleted");
        assert_eq!(after.files[0].patch, "");
        assert!(after.files[0].truncated);
        assert!(after.files[1].patch.contains("-earlier\n+base"));
    }

    #[test]
    fn repeated_turns_do_not_expose_junk_between_hunks_or_the_contents_of_a_link() {
        let main = repo();
        let root = main.path();
        local(root, &["config", "diff.interHunkContext", "10"]);
        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("target");
        fs::write(&outside, "private").unwrap();
        fs::write(root.join("new"), "first\nprivate gap\nlast\n").unwrap();
        fs::write(root.join("other"), "before").unwrap();
        let start = baseline(root).unwrap();
        fs::write(root.join("new"), "one\nprivate gap\ntwo\n").unwrap();
        fs::remove_file(root.join("other")).unwrap();
        symlink(&outside, root.join("other")).unwrap();
        let after = changes(root, &start).unwrap().unwrap();
        assert_eq!(after.preexisting, ["new", "other"]);
        assert!(after.files[0].patch.contains("+one"));
        assert!(after.files[0].patch.contains("+two"));
        assert!(!after.files[0].patch.contains("private gap"));
        assert_eq!(after.files[1].patch, "");
        assert!(after.files[1].truncated);
    }
}
