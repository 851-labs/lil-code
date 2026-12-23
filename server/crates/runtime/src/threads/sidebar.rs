//! Organization is independent of execution. The registry checks the read
//! or organize permission first. A filtered reader can see its own thread
//! flags but must never learn the names, order or membership of shared lists.

use super::Scope;
use crate::{Change, Error, Result, commit::Pending, db::Db, uid};
use lil_code_protocol::{
    Ack, CreateSection, DeleteSection, GroupThreads, MoveSection, RenameSection, SectionId, Sidebar,
};

fn changed() -> Pending<Ack> {
    Pending::new(Ack { ok: true }).notify(Change::Sidebar)
}

impl Scope<'_> {
    pub(super) fn shared_layout(&self) -> Result<&Db> {
        if !self.grant.unrestricted() {
            return Err(Error::forbidden());
        }
        Ok(self.db)
    }

    pub(crate) fn sidebar(&self) -> Result<Sidebar> {
        self.shared_layout()?.sidebar()
    }

    pub(crate) fn group_threads(&self, input: GroupThreads) -> Result<Pending<Ack>> {
        self.shared_layout()?.group_threads(input.group_by)?;
        Ok(changed())
    }

    pub(crate) fn create_section(&self, input: CreateSection) -> Result<Pending<SectionId>> {
        let db = self.shared_layout()?;
        let section_id = uid();
        db.create_section(&section_id, &input.name)?;
        Ok(Pending::new(SectionId { section_id }).notify(Change::Sidebar))
    }

    pub(crate) fn rename_section(&self, input: RenameSection) -> Result<Pending<Ack>> {
        self.shared_layout()?
            .rename_section(&input.section_id, &input.name)?;
        Ok(changed())
    }

    pub(crate) fn move_section(&self, input: MoveSection) -> Result<Pending<Ack>> {
        self.shared_layout()?
            .move_section(&input.section_id, input.before_section_id.as_deref())?;
        Ok(changed())
    }

    pub(crate) fn delete_section(&self, input: DeleteSection) -> Result<Pending<Ack>> {
        self.shared_layout()?.delete_section(&input.section_id)?;
        Ok(changed())
    }
}
