//! A QR code and a typed code carry the same founder, address and random
//! secret. Only a digest and the first authenticated redeemer persist here.

use std::net::SocketAddr;

use crate::{
    Error, Group, Reply, Result,
    membership::{MAX_GROUP, device_key, valid_addr},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh_base::SecretKey;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const LIFETIME_MS: u64 = 300_000;
const SECRET_LENGTH: usize = 43;
const MAX_CODE_BYTES: usize = 256;

/// Founder-local state for one outstanding invitation. Preserve this shape
/// across restarts so a lost welcome can be retried by the same endpoint.
#[derive(Serialize, Deserialize)]
pub struct PendingInvite {
    digest: [u8; 32],
    expires: u64,
    used: Option<String>,
}

impl PendingInvite {
    /// Exclusive expiry in Unix milliseconds.
    pub fn expires_at(&self) -> u64 {
        self.expires
    }

    fn accepts(&self, secret: &str, now: u64) -> bool {
        secret.len() == SECRET_LENGTH
            && now < self.expires
            && bool::from(
                self.digest
                    .ct_eq(blake3::hash(secret.as_bytes()).as_bytes()),
            )
    }
}

/// Pairing request. The device identity is always provided separately by
/// the authenticated connection. Never log the request or invitation code.
#[derive(Serialize, Deserialize)]
pub struct Join {
    secret: Zeroizing<String>,
    address: SocketAddr,
}

/// A successful admission or an authenticated retry of a lost welcome.
pub struct Admission {
    /// Return this group's signed document only after committing the change.
    pub group: Group,
    /// Store together with the new group. A retry requires neither write.
    pub consumed: Option<PendingInvite>,
}

impl Group {
    /// Check both before dialing the founder and again in the receipt
    /// transaction, since another invitation could have been issued meanwhile.
    pub fn can_join(&self, pending: Option<&PendingInvite>, now: u64) -> Result<()> {
        if self.generation() != 0 || pending.is_some_and(|invite| invite.expires > now) {
            return Err(Error::AlreadyPaired);
        }
        Ok(())
    }

    /// Build a code from 32 fresh cryptographically random bytes. The caller
    /// renders the code and replaces the previous pending invite.
    pub fn invite(&self, entropy: &[u8; 32], now: u64) -> Result<(String, PendingInvite)> {
        self.require_founder()?;
        if self.members().len() >= MAX_GROUP {
            return Err(Error::GroupFull);
        }
        let address = self.members().get(self.founder()).ok_or(Error::Forbidden)?;
        let secret = Zeroizing::new(B64.encode(entropy));
        let code = format!(
            "lil-code:1:{}:{address}:{}",
            self.founder(),
            secret.as_str()
        );
        let pending = PendingInvite {
            digest: *blake3::hash(secret.as_bytes()).as_bytes(),
            expires: now.checked_add(LIFETIME_MS).ok_or(Error::InvalidState)?,
            used: None,
        };
        Ok((code, pending))
    }

    /// Admit an authenticated endpoint. Only the first device at the exact
    /// address can retry, and never after expiry or revocation.
    pub fn admit(
        self,
        signer: &SecretKey,
        mut pending: PendingInvite,
        peer: &str,
        request: Join,
        now: u64,
    ) -> Result<Admission> {
        let address = request.address;
        if !valid_addr(address) || !pending.accepts(&request.secret, now) {
            return Err(Error::PairingFailed);
        }
        self.require_founder()?;
        if peer == self.founder() || self.removed().contains(peer) || device_key(peer).is_none() {
            return Err(Error::PairingFailed);
        }
        if let Some(used) = &pending.used {
            if used != peer || self.members().get(peer) != Some(&address) {
                return Err(Error::PairingFailed);
            }
            return Ok(Admission {
                group: self,
                consumed: None,
            });
        }
        if self.members().len() >= MAX_GROUP {
            return Err(Error::PairingFailed);
        }
        pending.used = Some(peer.to_owned());
        let mut roster = self.signed.roster;
        roster.members.insert(peer.to_owned(), address);
        Ok(Admission {
            group: roster.advance(signer)?,
            consumed: Some(pending),
        })
    }
}

/// Unredeemed invitation with both endpoints pinned. Borrows the sensitive
/// input, which the caller should clear immediately after the exchange.
pub struct Redemption<'a> {
    founder: &'a str,
    remote: SocketAddr,
    local: &'a str,
    address: SocketAddr,
    secret: &'a str,
}

impl<'a> Redemption<'a> {
    /// Parse a v1 invitation for this device and its bound listen address.
    pub fn parse(code: &'a str, local: &'a str, address: SocketAddr) -> Result<Self> {
        if code.len() > MAX_CODE_BYTES {
            return Err(Error::PairingFailed);
        }
        let parts: Vec<_> = code.trim().split(':').collect();
        let ["lil-code", "1", founder, ip, port, secret] = parts.as_slice() else {
            return Err(Error::PairingFailed);
        };
        if *founder == local || device_key(founder).is_none() || secret.len() != SECRET_LENGTH {
            return Err(Error::PairingFailed);
        }
        let remote = format!("{ip}:{port}")
            .parse()
            .map_err(|_| Error::PairingFailed)?;
        if !valid_addr(remote) || !valid_addr(address) {
            return Err(Error::PairingFailed);
        }
        Ok(Self {
            founder,
            remote,
            local,
            address,
            secret,
        })
    }

    /// Authenticate this exact founder identity when dialing this address.
    pub fn destination(&self) -> (&str, SocketAddr) {
        (self.founder, self.remote)
    }

    /// Make the single-use request for this pinned local address.
    pub fn request(&self) -> Join {
        Join {
            secret: Zeroizing::new(self.secret.to_owned()),
            address: self.address,
        }
    }

    /// Verify the founder's signature and both signed endpoint bindings.
    pub fn welcome<B, R>(self, reply: Reply<B, R>) -> Result<Group> {
        let Reply::Members(signed) = reply else {
            return Err(Error::PairingFailed);
        };
        signed.verify(self.founder)?;
        if signed.roster.members.get(self.local) != Some(&self.address)
            || signed.roster.members.get(self.founder) != Some(&self.remote)
        {
            return Err(Error::PairingFailed);
        }
        Ok(Group {
            signed,
            local: self.local.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_codes_are_rejected_before_dialing() {
        let key = SecretKey::generate();
        let local = SecretKey::generate().public().to_string();
        let address = ([127, 0, 0, 1], 12001).into();
        let group = Group::new(&key, address).unwrap();
        let token = B64.encode([1; 32]);
        let (code, _) = group.invite(&[1; 32], 50).unwrap();
        assert_eq!(
            code,
            format!("lil-code:1:{}:{address}:{token}", group.founder())
        );
        assert!(Redemption::parse(&format!(" {code}\n"), &local, address).is_ok());
        assert_eq!(
            Redemption::parse(&code, group.founder(), address).err(),
            Some(Error::PairingFailed)
        );
        for bad in [
            format!("{code}{}", " ".repeat(MAX_CODE_BYTES)),
            code.replace("lil-code:1:", "lil-code:2:"),
            code.replace(group.founder(), "unparseable"),
            code.replace("127.0.0.1", "0.0.0.0"),
            code.replace("12001", "0"),
            code.replace(&token, "truncated"),
            format!("{code}:trailing"),
        ] {
            assert_eq!(
                Redemption::parse(&bad, &local, address).err(),
                Some(Error::PairingFailed)
            );
        }
    }
}
