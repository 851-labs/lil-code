//! The API runs on the blocking pool under the server's existing writer lock.
//! Git owns its own index/ref locks. The state token also detects changes made
//! by another client, an editor or a local Git process between API calls.

mod branches;
mod commit;
mod index;
mod repository;
mod status;

use crate::{Change, Error, Result, api::Call, projects::checkout};
use lil_code_protocol::{
    Ack, Binding, GitBranch, GitBranchChange, GitBranches, GitCommit, GitCommitted, GitQuery,
    GitSelection, GitStatus,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

const CONTENT_LIMIT: u64 = 32 * 1024 * 1024;

fn stale() -> Error {
    Error::conflict(
        "stale_git_state",
        "Checkout changed. Refresh git.status and review again",
    )
}

/// A trusted checkout with verified Git metadata and one request deadline.
struct Checkout {
    root: PathBuf,
    admin: PathBuf,
    deadline: Instant,
}

/// The exact state used to authorize a write. Files hidden by protection
/// rules still count when deciding whether a branch switch is safe.
struct Review {
    checkout: Checkout,
    status: GitStatus,
    dirty: bool,
    working: BTreeMap<String, blake3::Hash>,
    branches: Vec<GitBranch>,
}

impl Call<'_> {
    fn git_checkout(&self, project: &str, thread: Option<&str>, write: bool) -> Result<Checkout> {
        let root = checkout::resolve(self, project, thread, write)?;
        let binding = self
            .db
            .local::<Binding>("binding", project)?
            .ok_or_else(Error::missing)?;
        Checkout::open(root, Path::new(&binding.path))
    }

    pub(crate) fn git_status(&self, p: GitQuery) -> Result<GitStatus> {
        let thread = p.thread_id.as_deref();
        let checkout = self.git_checkout(&p.project_id, thread, false)?;
        Ok(checkout.review(&p.project_id, thread)?.status)
    }

    pub(crate) fn git_branches(&self, p: GitQuery) -> Result<GitBranches> {
        self.git_checkout(&p.project_id, p.thread_id.as_deref(), false)?
            .branches()
    }

    fn git_write(&mut self, project: &str, thread: Option<&str>, expected: &str) -> Result<Review> {
        let checkout = self.git_checkout(project, thread, true)?;
        let review = checkout.review(project, thread)?;
        if review.status.blocked {
            return Err(Error::conflict(
                "git_blocked",
                "Resolve pending Git operations, conflicts or unsupported files locally",
            ));
        }
        if expected != review.status.state {
            return Err(stale());
        }
        self.changed = Some(Change::Project(project.to_owned()));
        Ok(review)
    }

    pub(crate) fn git_create(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .create_branch(&p.name)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_switch(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .switch_branch(&p.name)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_stage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .stage(&p.paths)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_unstage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .unstage(&p.paths)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_commit(&mut self, p: GitCommit) -> Result<GitCommitted> {
        self.git_write(&p.project_id, p.thread_id.as_deref(), &p.expected_state)?
            .commit(&p)
    }
}
