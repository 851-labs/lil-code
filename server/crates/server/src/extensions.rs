//! Device-local, opt-in access to reviewed project skills and plugin metadata.
//! Neither reading nor enabling a package grants its declared permissions.
//! The server stores only path and digest in this device's encrypted profile.
mod access;
mod manifest;

use crate::{App, Change, Error, Result, api::Call};
use access::Local;
use lil_code_protocol::{
    Ack, ExtensionContent, ExtensionEnable, ExtensionInspect, ExtensionList, ExtensionRevoke,
    Extensions, Grant,
};
use std::{collections::BTreeMap, sync::Arc};

const KIND: &str = "extensions";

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

impl Call<'_> {
    pub(crate) fn extension_enable(&mut self, p: ExtensionEnable) -> Result<Ack> {
        let mut local = Local::open(self, &p.project_id)?;
        let approved = local.approve(p.path, p.digest)?;
        self.save_extensions(p.project_id, approved)
    }

    pub(crate) fn extension_revoke(&mut self, p: ExtensionRevoke) -> Result<Ack> {
        // Missing and moved manifests can still have their permission removed.
        let mut approved = self
            .db
            .local::<Approvals>(KIND, &p.project_id)?
            .unwrap_or_default();
        approved.remove(&p.path).ok_or_else(Error::missing)?;
        self.save_extensions(p.project_id, &approved)
    }

    fn save_extensions(&mut self, project: String, approved: &Approvals) -> Result<Ack> {
        self.db.remember(KIND, &project, approved)?;
        self.changed = Some(Change::Project(project));
        Ok(Ack { ok: true })
    }
}
