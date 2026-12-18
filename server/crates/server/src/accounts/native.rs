//! This device's private binding maps one agent to one profile ID.
//! No native login file or provider token is stored or copied here.

use lil_code_protocol::{Account, BindAccount};

use super::{Profile, account_mismatch, account_view, key_agent, profile};
use crate::{
    db::Db,
    error::{Error, Result},
};

const NATIVE_LOGIN: &str = "nativeLogin";

/// A binding points at the local CLI's managed login, never at a token. The
/// CLI currently has one active login per provider on this device.
pub(crate) fn native_bound(db: &Db, account_id: &str, agent: &str) -> Result<bool> {
    Ok(db.local::<String>(NATIVE_LOGIN, agent)?.as_deref() == Some(account_id))
}

fn native_supported(provider: &str) -> bool {
    matches!(provider, "codex" | "claude")
}

pub(super) fn unbind(db: &Db, profile: &Profile) -> Result<()> {
    if native_bound(db, &profile.account_id, &profile.agent)? {
        db.conn.execute(
            "DELETE FROM private WHERE kind = ? AND id = ?",
            [NATIVE_LOGIN, &profile.agent],
        )?;
    }
    Ok(())
}

fn connect(db: &Db, p: &Profile) -> Result<()> {
    if key_agent(db, &p.account_id)?.is_some() {
        return Err(Error::conflict(
            "account_mismatch",
            "Use a separate named account without a portable key",
        ));
    }
    // Replication can retire an account without touching this local binding.
    // A tombstoned profile no longer reserves the device's login.
    if let Some(other) = db.local::<String>(NATIVE_LOGIN, &p.agent)?
        && other != p.account_id
        && db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records
             WHERE kind = 'account' AND id = ? AND body != 'null')",
            [&other],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Err(Error::conflict(
            "login_in_use",
            "Disconnect the previously bound account first",
        ));
    }
    db.remember(NATIVE_LOGIN, &p.agent, &p.account_id)
}

pub(super) fn bind_login(db: &Db, input: BindAccount) -> Result<Account> {
    let p = profile(db, &input.account_id)?;
    if !native_supported(&p.agent) {
        return Err(Error::invalid("This agent does not have a local sign-in"));
    }
    if input.connected {
        connect(db, &p)?;
    } else {
        unbind(db, &p)?;
    }
    account_view(db, p)
}

pub(crate) fn validate_native(db: &Db, id: &str, agent: &str) -> Result<()> {
    if !native_supported(agent)
        || profile(db, id)?.agent != agent
        || key_agent(db, id)?.is_some()
        || !native_bound(db, id, agent)?
    {
        return Err(account_mismatch());
    }
    Ok(())
}
