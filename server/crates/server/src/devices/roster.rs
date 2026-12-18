//! Membership is a single versioned document signed by the original founder.
//! Field order and the ordered collections below are part of the signed bytes.
//! Install membership, revoke unretained history and reset cursors atomically.

use super::stale;
use crate::{
    Change,
    api::Call,
    db::Db,
    devices::replica,
    error::{Error, Result},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh::{PublicKey, Signature};
use lil_code_protocol::{Ack, Device, Devices, Empty, RemoveDevice};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};

pub(super) const MAX_GROUP: usize = 64;
const MAX_ROSTER_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn valid_addr(address: SocketAddr) -> bool {
    let SocketAddr::V4(address) = address else {
        return false;
    };
    let ip = address.ip();
    address.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Roster {
    pub(super) founder: String,
    pub(super) generation: u64,
    pub(super) members: BTreeMap<String, SocketAddr>,
    pub(super) removed: BTreeSet<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Signed {
    pub(super) roster: Roster,
    pub(super) signature: String,
}

impl Roster {
    fn bytes(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(&("lil-code/members/1", self))?;
        if bytes.len() > MAX_ROSTER_BYTES {
            return Err(Error::invalid("Membership record exceeds 2 MiB"));
        }
        Ok(bytes)
    }

    pub(super) fn authorize(&self, id: &str) -> Result<()> {
        if self.members.contains_key(id) {
            Ok(())
        } else {
            Err(Error::forbidden())
        }
    }

    pub(super) fn require_founder(&self, db: &Db) -> Result<()> {
        if db.id() == self.founder {
            Ok(())
        } else {
            Err(Error::forbidden())
        }
    }

    pub(super) fn authority(&self) -> replica::Authority<'_> {
        replica::Authority {
            founder: &self.founder,
            active: self.members.keys().cloned().collect(),
            removed: &self.removed,
        }
    }

    pub(super) fn sign(self, db: &Db) -> Result<Signed> {
        self.require_founder(db)?;
        let signature = db.sign(&self.bytes()?);
        Ok(Signed {
            roster: self,
            signature,
        })
    }
}

impl Signed {
    pub(super) fn load(db: &Db) -> Result<Self> {
        db.local("group", "current")?.ok_or_else(Error::internal)
    }

    pub(super) fn verify(&self, founder: &str) -> Result<()> {
        let roster = &self.roster;
        if roster.founder != founder
            || !roster.members.contains_key(founder)
            || roster.members.len() > MAX_GROUP
            || roster.members.iter().any(|(id, address)| {
                id.parse::<PublicKey>().is_err()
                    || roster.removed.contains(id)
                    || !valid_addr(*address)
            })
        {
            return Err(Error::forbidden());
        }
        let key = founder
            .parse::<PublicKey>()
            .map_err(|_| Error::forbidden())?;
        let raw = B64
            .decode(&self.signature)
            .map_err(|_| Error::forbidden())?;
        let signature = Signature::try_from(raw.as_slice()).map_err(|_| Error::forbidden())?;
        key.verify(&roster.bytes()?, &signature)
            .map_err(|_| Error::forbidden())
    }

    /// Called under the same SQLite transaction as the authorization change.
    pub(super) fn install(&self, db: &Db) -> Result<()> {
        let roster = &self.roster;
        roster.authorize(&db.id())?;
        for id in &roster.removed {
            replica::prune(db, id)?;
        }
        db.conn.execute(
            "DELETE FROM private WHERE kind IN ('cursor','syncTime')",
            [],
        )?;
        db.remember("group", "current", self)
    }

    /// A stale document cannot authorize its sender. A newer document must
    /// preserve every revocation and include both endpoints.
    pub(super) fn install_if_newer(&self, local: &Signed, db: &Db, peer: &str) -> Result<bool> {
        let current = &local.roster;
        if self.roster.generation <= current.generation {
            current.authorize(peer)?;
            return Ok(false);
        }
        self.verify(&current.founder)?;
        self.roster.authorize(peer)?;
        if !current.removed.is_subset(&self.roster.removed) {
            return Err(stale());
        }
        self.install(db)?;
        Ok(true)
    }
}

/// Pin the exact founder-signed membership at both ends of a live call.
/// No peer-supplied address can override the local roster.
pub(crate) fn route(db: &Db, peer: &str) -> Result<(SocketAddr, String)> {
    let local = Signed::load(db)?;
    local.verify(&local.roster.founder)?;
    local.roster.authorize(&db.id())?;
    let address = local
        .roster
        .members
        .get(peer)
        .ok_or_else(Error::forbidden)?;
    Ok((*address, local.signature))
}

/// Reopening a paired profile with the same IP and port zero must keep the
/// signed port. New profiles use an ephemeral loopback address by default.
pub(crate) fn address(db: &Db, requested: Option<SocketAddr>) -> Result<SocketAddr> {
    let cached: Option<SocketAddr> = db.local("group", "listen")?;
    if let Some(address) = requested {
        if address.port() == 0
            && let Some(previous) = cached
            && address.ip() == previous.ip()
        {
            return Ok(previous);
        }
        return Ok(address);
    }
    Ok(cached.unwrap_or_else(|| ([127, 0, 0, 1], 0).into()))
}

/// Only a never-paired device can change its local binding here.
pub(crate) fn init(db: &Db, addr: SocketAddr) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    let id = db.id();
    if let Some(existing) = db.local::<Signed>("group", "current")? {
        existing.verify(&existing.roster.founder)?;
        if existing.roster.members.get(&id) != Some(&addr) {
            if existing.roster.generation != 0 {
                return Err(Error::conflict(
                    "address_changed",
                    "Restart with the original paired address",
                ));
            }
            let mut roster = existing.roster;
            roster.members.insert(id, addr);
            roster.sign(db)?.install(db)?;
            db.conn
                .execute("DELETE FROM private WHERE kind='invite'", [])?;
        }
    } else {
        Roster {
            founder: id.clone(),
            generation: 0,
            members: BTreeMap::from([(id, addr)]),
            removed: BTreeSet::new(),
        }
        .sign(db)?
        .install(db)?;
    }
    db.remember("group", "listen", &addr)?;
    tx.commit()?;
    Ok(())
}

impl Call<'_> {
    pub(crate) fn devices(&self, _: Empty) -> Result<Devices> {
        let roster = Signed::load(self.db)?.roster;
        let mut devices = vec![];
        for (id, address) in roster.members {
            let last_sync = self.db.local("syncTime", &id)?;
            devices.push(Device {
                device_id: id,
                address: address.to_string(),
                last_sync,
            });
        }
        Ok(Devices {
            device_id: self.db.id(),
            founder_id: roster.founder,
            devices,
            revoked: roster.removed.into_iter().collect(),
        })
    }

    pub(crate) fn revoke_device(&mut self, p: RemoveDevice) -> Result<Ack> {
        let mut roster = Signed::load(self.db)?.roster;
        roster.require_founder(self.db)?;
        if p.device_id == roster.founder {
            return Err(Error::invalid("The founder cannot remove itself"));
        }
        roster
            .members
            .remove(&p.device_id)
            .ok_or_else(Error::missing)?;
        // Retained rows carry separate attestations. A large history never
        // has to fit into the membership document or even one sync page.
        replica::freeze(self.db, &p.device_id)?;
        roster.removed.insert(p.device_id);
        roster.generation += 1;
        roster.sign(self.db)?.install(self.db)?;
        self.db
            .conn
            .execute("DELETE FROM private WHERE kind='invite'", [])?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
}
