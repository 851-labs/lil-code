//! Device-local, opt-in access to reviewed project skills and plugin metadata.
//! Neither reading nor enabling a package grants its declared permissions.
//! The server stores only path and digest in this device's encrypted profile.
mod access;
mod manifest;

use crate::{App, Change, Error, Result, commit::Pending, projects::checkout};
use access::Local;
use miso_protocol::{
    Ack, ExtensionContent, ExtensionEnable, ExtensionInspect, ExtensionList, ExtensionRevoke,
    Extensions, Grant,
};
use miso_store::kinds;
use std::{collections::BTreeMap, sync::Arc};

const KIND: kinds::Local<Approvals> = kinds::Local::new(kinds::private::EXTENSIONS);

type Approvals = BTreeMap<String, String>;

fn invalid() -> Error {
    Error::invalid("Unrecognized or oversized skill or plugin manifest")
}

impl App {
    pub(crate) fn extension_list(
        self: &Arc<Self>,
        grant: &Grant,
        p: ExtensionList,
    ) -> Result<Extensions> {
        access::read(self, grant, &p.project_id, |local| Ok(local.list()))
    }

    pub(crate) fn extension_inspect(
        self: &Arc<Self>,
        grant: &Grant,
        p: ExtensionInspect,
    ) -> Result<ExtensionContent> {
        access::read(self, grant, &p.project_id, |local| local.inspect(&p.path))
    }
}

impl checkout::Access<'_> {
    pub(crate) fn extension_enable(&self, p: ExtensionEnable) -> Result<Pending<Ack>> {
        let mut local = Local::open(self, &p.project_id)?;
        let approved = local.approve(p.path, p.digest)?;
        self.save_extensions(p.project_id, approved)
    }

    pub(crate) fn extension_revoke(&self, p: ExtensionRevoke) -> Result<Pending<Ack>> {
        // Missing and moved manifests can still have their permission removed.
        let mut approved = self.db.read_local(KIND, &p.project_id)?.unwrap_or_default();
        approved.remove(&p.path).ok_or_else(Error::missing)?;
        self.save_extensions(p.project_id, &approved)
    }

    fn save_extensions(&self, project: String, approved: &Approvals) -> Result<Pending<Ack>> {
        self.db.write_local(KIND, &project, approved)?;
        Ok(Pending::new(Ack { ok: true }).notify(Change::Project(project)))
    }
}
