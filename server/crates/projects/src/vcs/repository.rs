//! Verify the checkout and Git metadata before inspecting refs or the index.
//! Every Git command for one request shares the checkout's deadline.
use super::GitCheckout;
use crate::{
    Error, Result,
    git::{self, checked, unavailable},
};
use std::{
    fs,
    io::ErrorKind,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

impl GitCheckout {
    pub(super) fn open(root: crate::Checkout, source: crate::Checkout) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_secs(12);
        let admin = metadata(&root.path, &source.path)?;
        // Pin the admin directory now. Inspect config immediately before
        // running a Git command, including after a caller holds a review.
        Ok(Self {
            root,
            source,
            admin_id: crate::identity(&admin)?,
            admin,
            deadline,
        })
    }

    // The public handle can outlive the Git metadata and configuration
    // checked when it was opened. Revalidate before using that handle.
    pub(super) fn verify(&self) -> Result<()> {
        self.root.verify_root()?;
        self.source.verify_root()?;
        if metadata(&self.root.path, &self.source.path)? != self.admin
            || crate::identity(&self.admin)? != self.admin_id
        {
            return Err(super::stale());
        }
        self.validate_config()
    }

    pub(super) fn verify_write(&self) -> Result<()> {
        self.verify()?;
        if self.operation_in_progress()? {
            return Err(Error::GitBlocked);
        }
        Ok(())
    }

    pub(super) fn command(&self) -> Command {
        let mut cmd = git::git(&self.root.path);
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

    // Writes that accept an object, index entries or a message via stdin
    // return at most a single Git object ID.
    pub(super) fn checked_input(&self, command: &mut Command, input: &[u8]) -> Result<Vec<u8>> {
        let output = git::run_with_input(command, 128, self.deadline, Some(input))?;
        if output.truncated || !output.status.success() {
            return Err(unavailable());
        }
        Ok(output.bytes)
    }

    pub(super) fn operation_in_progress(&self) -> Result<bool> {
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
            blocked |= exists(&self.admin.join(name))?;
        }
        Ok(blocked)
    }

    fn validate_config(&self) -> Result<()> {
        if !git::repository(&self.root.path, self.deadline)? {
            return Err(unavailable());
        }
        let keys = checked(
            self.command().args([
                "config",
                "--local",
                "--no-includes",
                "--name-only",
                "--list",
                "-z",
            ]),
            self.deadline,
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
                return Err(Error::UnsupportedGitConfig);
            }
        }
        Ok(())
    }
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
        return Err(Error::NotGit);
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

pub(super) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.contains('\0')
        && path
            .split('/')
            .all(|c| !matches!(c, "" | "." | "..") && !c.eq_ignore_ascii_case(".git"))
}

pub(super) fn oid(text: &str) -> Result<String> {
    if matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(text.to_owned())
    } else {
        Err(unavailable())
    }
}

pub(super) fn output_oid(bytes: &[u8]) -> Result<String> {
    oid(std::str::from_utf8(bytes)
        .map_err(|_| unavailable())?
        .trim_end())
}
