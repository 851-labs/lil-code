//! Plan a safe deletion, then hold Git's HEAD and index locks while the
//! caller rechecks authority and Git performs the final clean-tree check.
mod admin;
mod contents;

use super::{digest, stale};
use crate::{
    Checkout, Error, Identity, Result,
    git::{checked, git, repository},
};
use std::{path::Path, time::Instant};

/// Caller-owned generations included in a worktree removal token. Adding
/// another user of the worktree invalidates an earlier cleanup preview.
pub struct CleanupScope<'a> {
    /// Identifier of the original worktree owner.
    pub owner: &'a str,
    /// Owner's current revision.
    pub revision: &'a str,
    /// Ordered identities and current revisions of all affected users.
    pub users: &'a [(&'a str, String)],
}

/// A clean, detached worktree verified against its original commit.
pub struct Cleanup {
    expected_state: String,
    admin: Identity,
    source: Checkout,
    folder: Checkout,
    base: String,
    index: String,
    deadline: Instant,
}

/// Git locks acquired against the reviewed administrative directory.
/// Dropping this value releases only the lock files we still own.
pub struct ReservedCleanup {
    plan: Cleanup,
    locks: [admin::GitLock; 2],
}

impl Checkout {
    /// Verify a managed worktree, including ignored files, reflog, blob
    /// contents and the base commit's reachability outside this worktree.
    /// The deadline may be shared by a batch of previews.
    pub fn cleanup(
        &self,
        source: &Checkout,
        base: &str,
        scope: CleanupScope<'_>,
        deadline: Instant,
    ) -> Result<Cleanup> {
        if !matches!(base.len(), 40 | 64)
            || !base.bytes().all(|b| b.is_ascii_hexdigit())
            || Instant::now() >= deadline
            || self.path.file_name().and_then(|n| n.to_str()) != Some(scope.owner)
        {
            return Err(unavailable());
        }
        source.verify_root()?;
        self.verify_root()?;
        let root = &source.path;
        let folder = &self.path;
        let admin = admin::verify(root, folder, base)?;
        if !repository(root, deadline)? || !repository(folder, deadline)? {
            return Err(unavailable());
        }
        if !base_reachable(root, base, deadline)? || !clean(folder, deadline)? {
            return Err(changed());
        }
        let index = contents::verify(folder, deadline)?;
        self.verify_root()?;
        // Preserve the field order of previously issued removal previews.
        let state = (
            scope.owner,
            scope.revision,
            scope.users,
            base,
            self.identity,
            admin,
            &index,
        );
        Ok(Cleanup {
            expected_state: digest(serde_json::to_vec(&state)?),
            admin,
            source: source.clone(),
            folder: self.clone(),
            base: base.to_owned(),
            index,
            deadline,
        })
    }
}

impl Cleanup {
    /// Return the opaque token for the caller's preview.
    pub fn expected_state(&self) -> &str {
        &self.expected_state
    }

    /// Compare the confirmed preview to a newly computed plan. Reserve the
    /// verified Git administrative directory against intervening writes.
    pub fn reserve(self, expected: &str) -> Result<ReservedCleanup> {
        if self.expected_state != expected {
            return Err(stale());
        }
        self.source.verify_root()?;
        self.folder.verify_root()?;
        let locks = admin::reserve(&self.source.path, &self.folder.path, &self.base, self.admin)?;
        Ok(ReservedCleanup { plan: self, locks })
    }
}

impl ReservedCleanup {
    /// Remove the worktree without forcing Git. Re-resolve the caller's
    /// authority under the reservation and supply the fresh checkout here.
    pub fn remove(self, authorized: &Checkout) -> Result<()> {
        let plan = &self.plan;
        plan.source.verify_root()?;
        plan.folder.verify_root()?;
        let source = &plan.source.path;
        let folder = &plan.folder.path;
        let verify_admin =
            || admin::verify_reserved(source, folder, &plan.base, plan.admin, &self.locks);
        verify_admin()?;
        // A directory can appear while the caller rechecks authority. Git
        // status alone misses empty directories and some stat-cache changes.
        if &plan.folder != authorized
            || !repository(source, plan.deadline)?
            || !repository(folder, plan.deadline)?
            || !clean(folder, plan.deadline)?
            || contents::verify(folder, plan.deadline)? != plan.index
            || !base_reachable(source, &plan.base, plan.deadline)?
        {
            return Err(changed());
        }
        verify_admin()?;
        checked(
            git(source).args(["worktree", "remove", "--"]).arg(folder),
            plan.deadline,
        )
        .map_err(|_| Error::WorktreeUncertain)?;
        Ok(())
    }
}

// The initial commit must remain reachable outside this worktree.
fn base_reachable(root: &Path, base: &str, deadline: Instant) -> Result<bool> {
    Ok(checked(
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
    .is_empty())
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

fn unavailable() -> Error {
    Error::WorktreeUnavailable
}

fn changed() -> Error {
    Error::WorktreeChanged
}
