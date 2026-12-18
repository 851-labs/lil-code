//! The QR and typed code carry exactly the same invitation. Serialize
//! redemption through the local commit without holding the DB over I/O.

use super::{
    roster::{install, load},
    wire::Request,
};
use crate::{
    App, Change,
    api::Call,
    db::{Db, ReceiptKey},
    error::{Error, Result},
    now,
};
use lil_code_protocol::{Ack, Grant, Invitation, Invite, Join};
use lil_code_sync::{
    Error as SyncError, Group, Join as PeerJoin, PendingInvite, Redemption, Signed,
};
use qrcode::{QrCode, render::svg};
use std::sync::{Arc, MutexGuard};
use zeroize::Zeroizing;

fn can_join(db: &Db) -> Result<()> {
    let group = load(db)?;
    let pending = db.local::<PendingInvite>("invite", "active")?;
    Ok(group.can_join(pending.as_ref(), now())?)
}

impl Call<'_> {
    pub(crate) fn invite(&mut self, _p: Invite) -> Result<Invitation> {
        let _pairing = self
            .app
            .pairing
            .try_lock()
            .map_err(|_| crate::threads::busy())?;
        let group = load(self.db)?;
        let (code, pending) = group.invite(&Zeroizing::new(rand::random()), now())?;
        self.app.transport()?;
        let qr_svg = QrCode::new(&code)
            .map_err(|_| Error::internal())?
            .render::<svg::Color>()
            .min_dimensions(360, 360)
            .build();
        self.db.remember("invite", "active", &pending)?;
        Ok(Invitation {
            code,
            qr_svg,
            expires_at: pending.expires_at(),
        })
    }
}

/// An interrupted redemption can be retried only with the original request
/// and device identity. Install the welcome atomically with its API receipt.
pub(crate) fn join(
    app: &Arc<App>,
    db: MutexGuard<'_, Db>,
    _: &Grant,
    input: Join,
    key: &ReceiptKey<'_>,
) -> Result<Ack> {
    let code = Zeroizing::new(input.code);
    let _pairing = app.pairing.try_lock().map_err(|_| crate::threads::busy())?;
    can_join(&db)?;
    let id = db.id();
    db.remember("joining", &key.request, key.fingerprint.as_bytes())?;
    drop(db);

    let welcome = tokio::runtime::Handle::current().block_on(app.redeem(&id, &code))?;
    drop(code);
    let db = app.lock()?;
    let tx = db.transaction()?;
    can_join(&db)?;
    install(&db, &welcome)?;
    db.forget("joining", &key.request)?;
    let ack = Ack { ok: true };
    key.insert(&db, &ack)?;
    tx.commit()?;
    app.notify(Change::Refresh);
    Ok(ack)
}

/// A failed founder transaction rolls back both invitation use and membership.
/// Replaying a lost welcome leaves the stored roster and cursors untouched.
pub(super) fn admit(db: &Db, peer: &str, request: PeerJoin) -> Result<Signed> {
    let active = db
        .local("invite", "active")?
        .ok_or(SyncError::PairingFailed)?;
    let admission = load(db)?.admit(&db.transport_key(), active, peer, request, now())?;
    if let Some(consumed) = admission.consumed {
        db.remember("invite", "active", &consumed)?;
        install(db, &admission.group)?;
    }
    Ok(admission.group.into_signed())
}

impl App {
    async fn redeem(&self, me: &str, code: &str) -> Result<Group> {
        let invitation = Redemption::parse(code, me, self.transport()?.address())?;
        let (id, remote) = invitation.destination();
        let reply = self
            .exchange(id, remote, Request::Join(invitation.request()))
            .await?;
        Ok(invitation.welcome(reply)?)
    }
}
