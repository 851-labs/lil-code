//! Persistence for verified membership. All changes use the same profile
//! transaction as any history retention, cursor reset or API receipt.

use crate::{
    Change,
    commit::Pending,
    db::{Db, replica},
    error::{Error, Result},
};
use miso_protocol::{Ack, Device, Devices, RemoveDevice};
use miso_store::kinds;
use miso_sync::{Group, Signed, listen_address};
use std::net::SocketAddr;

const ROSTER: kinds::Local<Signed> = kinds::Local::new(kinds::private::GROUP);
const LISTEN: kinds::Local<SocketAddr> = kinds::Local::new(kinds::private::GROUP);

pub(super) fn load(db: &Db) -> Result<Group> {
    let signed = db
        .read_local(ROSTER, "current")?
        .ok_or_else(Error::internal)?;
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
    db.write_local(ROSTER, "current", group.signed())
}

/// Live commands check this pin again after network I/O.
pub(crate) fn route(db: &Db, peer: &str) -> Result<(SocketAddr, String)> {
    let group = load(db)?;
    let (address, signature) = group.route(peer)?;
    Ok((address, signature.to_owned()))
}

pub(crate) fn address(db: &Db, requested: Option<SocketAddr>) -> Result<SocketAddr> {
    Ok(listen_address(db.read_local(LISTEN, "listen")?, requested))
}

pub(crate) fn init(db: &Db, addr: SocketAddr) -> Result<()> {
    let tx = db.transaction()?;
    let key = db.transport_key();
    if let Some(signed) = db.read_local(ROSTER, "current")? {
        if let Some(group) = Group::restore(signed, db.id())?.rebind(&key, addr)? {
            install(db, &group)?;
            db.clear_invites()?;
        }
    } else {
        install(db, &Group::new(&key, addr)?)?;
    }
    db.write_local(LISTEN, "listen", &addr)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn list(db: &Db) -> Result<Devices> {
    let group = load(db)?;
    let mut devices = vec![];
    for (id, address) in group.members() {
        devices.push(Device {
            device_id: id.clone(),
            address: address.to_string(),
            last_sync: db.read_local(kinds::SYNC_TIME, id)?,
        });
    }
    Ok(Devices {
        device_id: db.id(),
        founder_id: group.founder().to_owned(),
        devices,
        revoked: group.removed().iter().cloned().collect(),
    })
}

pub(crate) fn revoke_device(db: &Db, input: RemoveDevice) -> Result<Pending<Ack>> {
    let group = load(db)?.revoke(&db.transport_key(), &input.device_id)?;
    // Freeze retained records before install prunes unauthenticated history.
    replica::freeze(db, &input.device_id)?;
    install(db, &group)?;
    db.clear_invites()?;
    Ok(Pending::new(Ack { ok: true })
        .authority_changed()
        .notify(Change::Refresh))
}
