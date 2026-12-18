//! Resolve local read/write authority under the existing server lock. The
//! projects crate validates Git state and consumes each write review once.
use crate::{Change, Result, commit::Pending, projects::checkout};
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

    pub(crate) fn git_create(&self, p: GitBranchChange) -> Result<Pending<Ack>> {
        self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?
            .create_branch(&p)?;
        Ok(changed(p.project_id))
    }

    pub(crate) fn git_switch(&self, p: GitBranchChange) -> Result<Pending<Ack>> {
        self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?
            .switch_branch(&p)?;
        Ok(changed(p.project_id))
    }

    pub(crate) fn git_stage(&self, p: GitSelection) -> Result<Pending<Ack>> {
        self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?
            .stage(&p)?;
        Ok(changed(p.project_id))
    }

    pub(crate) fn git_unstage(&self, p: GitSelection) -> Result<Pending<Ack>> {
        self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?
            .unstage(&p)?;
        Ok(changed(p.project_id))
    }

    pub(crate) fn git_commit(&self, p: GitCommit) -> Result<Pending<GitCommitted>> {
        let write = self.git_checkout(&p.project_id, p.thread_id.as_deref(), true)?;
        Ok(Pending::new(write.commit(&p)?).notify(Change::Project(p.project_id)))
    }
}

fn changed(project_id: String) -> Pending<Ack> {
    Pending::new(Ack { ok: true }).notify(Change::Project(project_id))
}
