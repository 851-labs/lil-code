//! Git owns its index and ref locks. The state token detects intervening
//! changes by another client, an editor or a local Git process.
mod branches;
mod commit;
mod index;
mod repository;
mod status;
#[cfg(test)]
mod tests;

use crate::{Checkout, Error, Identity, Result};
use lil_code_protocol::{
    GitBranch, GitBranchChange, GitCommit, GitCommitted, GitSelection, GitStatus,
};
use std::{collections::BTreeMap, path::PathBuf, process::Command, time::Instant};

const CONTENT_LIMIT: u64 = 32 * 1024 * 1024;

fn stale() -> Error {
    Error::StaleGitState
}

/// Keep a known Git refusal distinct from an interrupted update. A timeout,
/// broken pipe or signal can arrive after the ref or checkout has changed.
fn run_update(command: &mut Command, input: Option<&[u8]>, deadline: Instant) -> Result<bool> {
    if Instant::now() >= deadline {
        return Err(Error::GitUnavailable);
    }
    let result = crate::git::run_with_input(command, 1024, deadline, input)
        .map_err(|_| Error::GitUncertain)?;
    if result.truncated || result.status.code().is_none() {
        return Err(Error::GitUncertain);
    }
    Ok(result.status.success())
}

/// A verified repository with a single request deadline.
pub struct GitCheckout {
    root: Checkout,
    source: Checkout,
    admin: PathBuf,
    admin_id: Identity,
    deadline: Instant,
}

// Keep the verified state private. No caller can retain it between the
// state comparison and the write or reuse it for a second operation.
struct Review<'a> {
    project: &'a str,
    thread: Option<&'a str>,
    checkout: GitCheckout,
    status: GitStatus,
    dirty: bool,
    working: BTreeMap<String, blake3::Hash>,
    branches: Vec<GitBranch>,
}

impl Review<'_> {
    // A nonzero exit can follow a partial write. For example, switch may
    // update the index and working files before failing to write HEAD.
    fn update(self, command: &mut Command, input: Option<&[u8]>, refused: Error) -> Result<()> {
        if run_update(command, input, self.checkout.deadline)? {
            return Ok(());
        }
        let after = self.checkout.status(self.project, self.thread);
        match after {
            Ok(status) if status.state == self.status.state => Err(refused),
            _ => Err(Error::GitUncertain),
        }
    }
}

impl Checkout {
    /// Inspect this checkout as a local Git repository. Pass the original
    /// project binding as `source`, including for linked worktrees.
    pub fn git(&self, source: &Checkout) -> Result<GitCheckout> {
        self.verify_root()?;
        source.verify_root()?;
        GitCheckout::open(self.clone(), source.clone())
    }
}

impl GitCheckout {
    /// Read visible changes, staged patch and a project-scoped state token.
    pub fn status(self, project: &str, thread: Option<&str>) -> Result<GitStatus> {
        Ok(self.review(project, thread)?.status)
    }

    /// Create a local branch at the reviewed commit without switching.
    pub fn create_branch(self, p: &GitBranchChange) -> Result<()> {
        self.checked(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .create_branch(&p.name)
    }

    /// Switch to an existing branch only from a fully clean checkout.
    pub fn switch_branch(self, p: &GitBranchChange) -> Result<()> {
        self.checked(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .switch_branch(&p.name)
    }

    /// Stage the selected paths using the exact bytes that were reviewed.
    pub fn stage(self, p: &GitSelection) -> Result<()> {
        self.checked(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .stage(&p.paths)
    }

    /// Remove selected index changes without touching working files.
    pub fn unstage(self, p: &GitSelection) -> Result<()> {
        self.checked(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .unstage(&p.paths)
    }

    /// Commit the reviewed tree with the supplied author and message.
    pub fn commit(self, p: &GitCommit) -> Result<GitCommitted> {
        self.checked(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .commit(p)
    }

    fn checked<'a>(
        self,
        project: &'a str,
        thread: Option<&'a str>,
        expected: &str,
    ) -> Result<Review<'a>> {
        let review = self.review(project, thread)?;
        if review.status.blocked {
            return Err(Error::GitBlocked);
        }
        if expected != review.status.state {
            return Err(stale());
        }
        Ok(review)
    }
}
