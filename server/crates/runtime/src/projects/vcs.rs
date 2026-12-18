//! Resolve local read/write authority under the existing server lock. The
//! projects crate validates Git state and consumes each write review once.
#[cfg(test)]
mod tests;

use crate::{Change, Error, Result, commit::HostWrite, projects::checkout};
use lil_code_projects::GitCheckout;
use lil_code_protocol::{
    Ack, GitBranchChange, GitBranches, GitCommit, GitCommitted, GitQuery, GitSelection, GitStatus,
};

impl checkout::Access<'_> {
    fn git_checkout(
        &self,
        project: &str,
        thread: Option<&str>,
        write: bool,
    ) -> Result<GitCheckout> {
        let root = checkout::trusted(self, project, thread, write)?;
        if thread.is_some() {
            let source = checkout::trusted(self, project, None, false)?;
            Ok(root.git(&source)?)
        } else {
            Ok(root.git(&root)?)
        }
    }

    pub(crate) fn git_status(&self, p: GitQuery) -> Result<GitStatus> {
        let thread = p.thread_id.as_deref();
        let checkout = self.git_checkout(&p.project_id, thread, false)?;
        Ok(checkout.status(&p.project_id, thread)?)
    }

    pub(crate) fn git_branches(&self, p: GitQuery) -> Result<GitBranches> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), false)?;
        Ok(checkout.branches()?)
    }

    pub(crate) fn git_create(&self, p: GitBranchChange, write: HostWrite<'_>) -> Result<Ack> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        write.apply(Some(Change::Project(p.project_id.clone())), || {
            checkout.create_branch(&p)?;
            Ok(Ack { ok: true })
        })
    }

    pub(crate) fn git_switch(&self, p: GitBranchChange, write: HostWrite<'_>) -> Result<Ack> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        write.apply(Some(Change::Project(p.project_id.clone())), || {
            checkout.switch_branch(&p)?;
            Ok(Ack { ok: true })
        })
    }

    pub(crate) fn git_stage(&self, p: GitSelection, write: HostWrite<'_>) -> Result<Ack> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        write.apply(Some(Change::Project(p.project_id.clone())), || {
            checkout.stage(&p)?;
            Ok(Ack { ok: true })
        })
    }

    pub(crate) fn git_unstage(&self, p: GitSelection, write: HostWrite<'_>) -> Result<Ack> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        write.apply(Some(Change::Project(p.project_id.clone())), || {
            checkout.unstage(&p)?;
            Ok(Ack { ok: true })
        })
    }

    pub(crate) fn git_commit(&self, p: GitCommit, write: HostWrite<'_>) -> Result<GitCommitted> {
        let checkout = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        write.apply(Some(Change::Project(p.project_id.clone())), || {
            Ok(checkout.commit(&p)?)
        })
    }
}

pub(crate) fn uncertain() -> Error {
    lil_code_projects::Error::GitUncertain.into()
}
