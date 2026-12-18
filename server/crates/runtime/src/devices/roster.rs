//! Persistence for verified membership. All changes use the same profile
//! transaction as any history retention, cursor reset or API receipt.

use crate::{
    Change,
    api::Call,
    db::{Db, replica},
    error::{Error, Result},
};
use lil_code_protocol::{Ack, Device, Devices, Empty, RemoveDevice};
use lil_code_sync::{Group, Signed, listen_address};
use std::net::SocketAddr;

pub(super) fn load(db: &Db) -> Result<Group> {
    let signed = db.local("group", "current")?.ok_or_else(Error::internal)?;
    Ok(Group::restore(signed, db.id())?)
}

pub(super) fn authority(group: &Group) -> replica::Authority<'_> {
    replica::Authority {
        founder: group.founder(),
        active: group.members().keys().cloned().collect(),
        removed: group.removed(),
    }
}

pub(super) fn install(db: &Db, group: &Group) -> Result<()> {
    for id in group.removed() {
        replica::prune(db, id)?;
    }
    db.reset_sync_cursors()?;
    db.remember("group", "current", group.signed())
}

/// Live commands check this pin again after network I/O.
pub(crate) fn route(db: &Db, peer: &str) -> Result<(SocketAddr, String)> {
    let group = load(db)?;
    let (address, signature) = group.route(peer)?;
    Ok((address, signature.to_owned()))
}

pub(crate) fn address(db: &Db, requested: Option<SocketAddr>) -> Result<SocketAddr> {
    Ok(listen_address(db.local("group", "listen")?, requested))
}

pub(crate) fn init(db: &Db, addr: SocketAddr) -> Result<()> {
    let tx = db.transaction()?;
    let key = db.transport_key();
    if let Some(signed) = db.local::<Signed>("group", "current")? {
        if let Some(group) = Group::restore(signed, db.id())?.rebind(&key, addr)? {
            install(db, &group)?;
            db.clear_invites()?;
        }
    } else {
        install(db, &Group::new(&key, addr)?)?;
    }
    db.remember("group", "listen", &addr)?;
    tx.commit()?;
    Ok(())
}

impl Call<'_> {
    pub(crate) fn devices(&self, _: Empty) -> Result<Devices> {
        let group = load(self.db)?;
        let mut devices = vec![];
        for (id, address) in group.members() {
            devices.push(Device {
                device_id: id.clone(),
                address: address.to_string(),
                last_sync: self.db.local("syncTime", id)?,
            });
        }
        Ok(Devices {
            device_id: self.db.id(),
            founder_id: group.founder().to_owned(),
            devices,
            revoked: group.removed().iter().cloned().collect(),
        })
    }

    pub(crate) fn revoke_device(&mut self, p: RemoveDevice) -> Result<Ack> {
        let group = load(self.db)?.revoke(&self.db.transport_key(), &p.device_id)?;
        // Freeze retained records before install prunes unauthenticated history.
        replica::freeze(self.db, &p.device_id)?;
        install(self.db, &group)?;
        self.db.clear_invites()?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
}
