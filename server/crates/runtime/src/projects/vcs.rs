//! Resolve local read/write authority under the existing server lock. The
//! projects crate validates Git state and consumes each write review once.
use crate::{Change, Result, api::Call, projects::checkout};
use lil_code_projects::GitCheckout;
use lil_code_protocol::{
    Ack, GitBranchChange, GitBranches, GitCommit, GitCommitted, GitQuery, GitSelection, GitStatus,
};

impl Call<'_> {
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

    fn git_write(&mut self, project: &str, thread: Option<&str>) -> Result<GitCheckout> {
        let checkout = self.git_checkout(project, thread, true)?;
        self.changed = Some(Change::Project(project.to_owned()));
        Ok(checkout)
    }

    pub(crate) fn git_create(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref())?
            .create_branch(&p)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_switch(&mut self, p: GitBranchChange) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref())?
            .switch_branch(&p)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_stage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref())?
            .stage(&p)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_unstage(&mut self, p: GitSelection) -> Result<Ack> {
        self.git_write(&p.project_id, p.thread_id.as_deref())?
            .unstage(&p)?;
        Ok(Ack { ok: true })
    }

    pub(crate) fn git_commit(&mut self, p: GitCommit) -> Result<GitCommitted> {
        let write = self.git_write(&p.project_id, p.thread_id.as_deref())?;
        Ok(write.commit(&p)?)
    }
}
