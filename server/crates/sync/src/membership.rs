//! The v1 signature covers an ordered JSON tuple. Preserve the field order,
//! sorted maps and sets, and the domain separator when changing this module.

use crate::{Error, Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh_base::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
};

pub(crate) const MAX_GROUP: usize = 64;
const MAX_ROSTER_BYTES: usize = 2 * 1024 * 1024;

/// Keep the signed port when restarting on the same IP with port zero.
/// A new profile without a requested address defaults to loopback.
pub fn listen_address(cached: Option<SocketAddr>, requested: Option<SocketAddr>) -> SocketAddr {
    if let Some(address) = requested {
        if address.port() == 0
            && let Some(previous) = cached
            && address.ip() == previous.ip()
        {
            return previous;
        }
        return address;
    }
    cached.unwrap_or_else(|| ([127, 0, 0, 1], 0).into())
}

pub(crate) fn valid_addr(address: SocketAddr) -> bool {
    let SocketAddr::V4(address) = address else {
        return false;
    };
    let ip = address.ip();
    address.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast()
}

// Iroh also parses base32, but member and revocation sets use the exact
// lowercase hex string returned by the authenticated connection.
pub(crate) fn device_key(id: &str) -> Option<PublicKey> {
    if id.len() != 64 {
        return None;
    }
    let key = id.parse::<PublicKey>().ok()?;
    (key.to_string() == id).then_some(key)
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Roster {
    founder: String,
    pub(crate) generation: u64,
    pub(crate) members: BTreeMap<String, SocketAddr>,
    pub(crate) removed: BTreeSet<String>,
}

/// Opaque v1 membership document for storage or transmission. Deserialization
/// alone conveys no authority. Use a pinned invitation or an existing group
/// to authenticate a document received from a peer.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub(crate) roster: Roster,
    pub(crate) signature: String,
}

/// A verified snapshot bound to this device. Roster edits consume a snapshot
/// and yield its replacement, leaving persistence to the caller.
pub struct Group {
    pub(crate) local: String,
    pub(crate) signed: Signed,
}

impl Roster {
    fn bytes(&self) -> Result<Vec<u8>> {
        let bytes =
            serde_json::to_vec(&("lil-code/members/1", self)).map_err(|_| Error::InvalidState)?;
        if bytes.len() > MAX_ROSTER_BYTES {
            return Err(Error::RosterTooLarge);
        }
        Ok(bytes)
    }

    fn sign(self, signer: &SecretKey) -> Result<Group> {
        if signer.public().to_string() != self.founder {
            return Err(Error::Forbidden);
        }
        let signature = B64.encode(signer.sign(&self.bytes()?).to_bytes());
        Ok(Group {
            local: self.founder.clone(),
            signed: Signed {
                roster: self,
                signature,
            },
        })
    }

    pub(crate) fn advance(mut self, signer: &SecretKey) -> Result<Group> {
        self.generation = self.generation.checked_add(1).ok_or(Error::InvalidState)?;
        self.sign(signer)
    }
}

impl Signed {
    pub(crate) fn verify(&self, founder: &str) -> Result<()> {
        let roster = &self.roster;
        let key = device_key(founder).ok_or(Error::Forbidden)?;
        if roster.founder != founder
            || self.signature.len() != 86
            || !roster.members.contains_key(founder)
            || roster.members.len() > MAX_GROUP
            || roster.members.iter().any(|(id, address)| {
                (id != founder && device_key(id).is_none())
                    || roster.removed.contains(id)
                    || !valid_addr(*address)
            })
        {
            return Err(Error::Forbidden);
        }
        let raw = B64.decode(&self.signature).map_err(|_| Error::Forbidden)?;
        let signature = Signature::try_from(raw.as_slice()).map_err(|_| Error::Forbidden)?;
        key.verify(&roster.bytes()?, &signature)
            .map_err(|_| Error::Forbidden)
    }
}

impl Group {
    /// Create a founder's unpaired, generation-zero roster at a bound address.
    pub fn new(key: &SecretKey, address: SocketAddr) -> Result<Self> {
        if !valid_addr(address) {
            return Err(Error::Forbidden);
        }
        let founder = key.public().to_string();
        Roster {
            founder: founder.clone(),
            generation: 0,
            members: BTreeMap::from([(founder, address)]),
            removed: BTreeSet::new(),
        }
        .sign(key)
    }

    /// Reopen the last committed document from this profile's private store.
    /// Only that store can supply the initial trust anchor. For peer input use
    /// [`Self::plan_pull`], [`Self::refresh`] or [`crate::Redemption::welcome`].
    pub fn restore(signed: Signed, local: String) -> Result<Self> {
        signed.verify(&signed.roster.founder)?;
        let group = Self { local, signed };
        group.authorize(&group.local)?;
        Ok(group)
    }

    /// Change the address of a never-paired profile. If a replacement is
    /// returned, invalidate any outstanding invitation in the same commit.
    pub fn rebind(self, key: &SecretKey, address: SocketAddr) -> Result<Option<Self>> {
        if self.members().get(&self.local) == Some(&address) {
            return Ok(None);
        }
        if self.generation() != 0 {
            return Err(Error::AddressChanged);
        }
        self.require_founder()?;
        if !valid_addr(address) {
            return Err(Error::Forbidden);
        }
        let mut roster = self.signed.roster;
        roster.members.insert(self.local, address);
        roster.sign(key).map(Some)
    }

    /// Persist this exact document, including its original signature.
    pub fn signed(&self) -> &Signed {
        &self.signed
    }

    /// Transfer the signed document to a peer frame without cloning it.
    pub fn into_signed(self) -> Signed {
        self.signed
    }

    /// Device ID of the sole signer of group changes.
    pub fn founder(&self) -> &str {
        &self.signed.roster.founder
    }

    /// Monotonic roster version. Every change invalidates both sync cursors.
    pub fn generation(&self) -> u64 {
        self.signed.roster.generation
    }

    /// Active device IDs and their founder-signed addresses.
    pub fn members(&self) -> &BTreeMap<String, SocketAddr> {
        &self.signed.roster.members
    }

    /// Consume this snapshot for polling, excluding the local endpoint.
    pub fn into_peers(self) -> BTreeMap<String, SocketAddr> {
        let mut members = self.signed.roster.members;
        members.remove(&self.local);
        members
    }

    /// Permanently revoked device IDs, including those from older generations.
    pub fn removed(&self) -> &BTreeSet<String> {
        &self.signed.roster.removed
    }

    pub(crate) fn require_founder(&self) -> Result<()> {
        if self.local != self.founder() {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    pub(crate) fn authorize(&self, peer: &str) -> Result<()> {
        if !self.members().contains_key(peer) {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    /// Pin both address and exact membership signature for a live call.
    /// Recheck this pair against the committed group after the round trip.
    pub fn route(&self, peer: &str) -> Result<(SocketAddr, &str)> {
        let address = self.members().get(peer).ok_or(Error::Forbidden)?;
        Ok((*address, &self.signed.signature))
    }

    /// Remove an active peer forever. Attest retained history before installing
    /// the returned group and clear any outstanding invitation atomically.
    pub fn revoke(self, signer: &SecretKey, peer: &str) -> Result<Self> {
        self.require_founder()?;
        if self.founder() == peer {
            return Err(Error::FounderRemoval);
        }
        let mut roster = self.signed.roster;
        roster.members.remove(peer).ok_or(Error::Missing)?;
        roster.removed.insert(peer.to_owned());
        roster.advance(signer)
    }
}

#[cfg(test)]
mod tests;
