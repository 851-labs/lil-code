//! The QR and typed code carry exactly the same high-entropy invitation.
//! The joining device pins the founder. The founder binds the invitation to
//! the authenticated peer ID and listen address on first use.

use super::{
    Signed,
    roster::{MAX_GROUP, valid_addr},
    wire::{Reply, Request},
};
use crate::{
    App, Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    now, token,
};
use lil_code_protocol::{Ack, Invitation, Invite, Join};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use subtle::ConstantTimeEq;

const LIFETIME_MS: u64 = 300_000;
const SECRET_LENGTH: usize = 43;
const MAX_CODE_BYTES: usize = 256;

pub(super) fn pairing_failed() -> Error {
    Error::conflict(
        "pairing_failed",
        "Check the invitation, device identity and connection",
    )
}

#[derive(Serialize, Deserialize)]
struct PendingInvite {
    digest: [u8; 32],
    expires: u64,
    used: Option<String>,
}

impl PendingInvite {
    fn accepts(&self, secret: &str) -> bool {
        secret.len() == SECRET_LENGTH
            && now() < self.expires
            && bool::from(
                self.digest
                    .ct_eq(blake3::hash(secret.as_bytes()).as_bytes()),
            )
    }
}

/// Checked before the network request and again in the local receipt transaction.
pub(crate) fn can_join(db: &Db) -> Result<()> {
    let current = Signed::load(db)?;
    let pending = db
        .local::<PendingInvite>("invite", "active")?
        .is_some_and(|i| i.expires > now());
    if current.roster.generation != 0 || pending {
        return Err(Error::conflict(
            "already_paired",
            "Use an unpaired device without a pending invitation",
        ));
    }
    Ok(())
}

impl Call<'_> {
    pub(crate) fn invite(&mut self, _p: Invite) -> Result<Invitation> {
        let group = Signed::load(self.db)?;
        group.roster.require_founder(self.db)?;
        if group.roster.members.len() >= MAX_GROUP {
            return Err(Error::invalid("Group is full"));
        }
        let secret = token();
        let code = format!(
            "lil-code:1:{}:{}:{}",
            self.db.id(),
            self.app.transport()?.address(),
            secret
        );
        let expires_at = now() + LIFETIME_MS;
        let qr_svg = QrCode::new(&code)
            .map_err(|_| Error::internal())?
            .render::<svg::Color>()
            .min_dimensions(360, 360)
            .build();
        self.db.remember(
            "invite",
            "active",
            &PendingInvite {
                digest: *blake3::hash(secret.as_bytes()).as_bytes(),
                expires: expires_at,
                used: None,
            },
        )?;
        Ok(Invitation {
            code,
            qr_svg,
            expires_at,
        })
    }

    pub(crate) fn join(&mut self, _: Join) -> Result<Ack> {
        can_join(self.db)?;
        self.welcome
            .take()
            .ok_or_else(pairing_failed)?
            .install(self.db)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }
}

/// Called inside the founder's peer transaction. Failure rolls back both the
/// invitation consumption and the roster change.
pub(super) fn admit(db: &Db, peer: String, address: SocketAddr, secret: &str) -> Result<Signed> {
    let mut active = db
        .local::<PendingInvite>("invite", "active")?
        .ok_or_else(pairing_failed)?;
    if !valid_addr(address) || !active.accepts(secret) {
        return Err(pairing_failed());
    }
    let mut roster = Signed::load(db)?.roster;
    roster.require_founder(db)?;
    if peer == roster.founder || roster.removed.contains(&peer) {
        return Err(pairing_failed());
    }
    // Retry a lost welcome only for the identical authenticated endpoint.
    if let Some(used) = active.used {
        if used != peer || roster.members.get(&peer) != Some(&address) {
            return Err(pairing_failed());
        }
        return roster.sign(db);
    }
    if roster.members.len() >= MAX_GROUP {
        return Err(pairing_failed());
    }
    active.used = Some(peer.clone());
    db.remember("invite", "active", &active)?;
    roster.members.insert(peer, address);
    roster.generation += 1;
    let signed = roster.sign(db)?;
    signed.install(db)?;
    Ok(signed)
}

impl App {
    pub(crate) async fn redeem(&self, me: &str, code: String) -> Result<Signed> {
        if code.len() > MAX_CODE_BYTES {
            return Err(pairing_failed());
        }
        let parts: Vec<_> = code.trim().split(':').collect();
        let ["lil-code", "1", id, ip, port, secret] = parts.as_slice() else {
            return Err(pairing_failed());
        };
        if *id == me || secret.len() != SECRET_LENGTH {
            return Err(pairing_failed());
        }
        let remote = format!("{ip}:{port}")
            .parse()
            .map_err(|_| pairing_failed())?;
        let addr = self.transport()?.address();
        let Reply::Members(welcome) = self
            .exchange(
                id,
                remote,
                Request::Join {
                    secret: secret.to_string(),
                    address: addr,
                },
            )
            .await?
        else {
            return Err(pairing_failed());
        };
        welcome.verify(id)?;
        if welcome.roster.members.get(me) != Some(&addr)
            || welcome.roster.members.get(*id) != Some(&remote)
        {
            return Err(pairing_failed());
        }
        Ok(welcome)
    }
}
