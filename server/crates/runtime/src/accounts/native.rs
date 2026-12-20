//! This device's private binding maps one agent to one profile ID.
//! No native login file or provider token is stored or copied here.

use lil_code_protocol::{Account, AccountAuth, BindAccount};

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

pub(super) fn unbind(db: &Db, profile: &Profile) -> Result<()> {
    if native_bound(db, &profile.account_id, &profile.agent)? {
        db.forget(NATIVE_LOGIN, &profile.agent)?;
    }
    Ok(())
}

pub(crate) fn check_binding(db: &Db, account: &str, agent: &str) -> Result<()> {
    profile(db, account)?.check_identity(agent, AccountAuth::Subscription)?;
    if key_agent(db, account)?.is_some() {
        return Err(account_mismatch());
    }
    // Replication can retire an account without touching this local binding.
    // A tombstoned profile no longer reserves the device's login.
    if let Some(other) = db.local::<String>(NATIVE_LOGIN, agent)?
        && other != account
        && db.account_exists(&other)?
    {
        return Err(Error::conflict(
            "login_in_use",
            "Disconnect the previously bound account first",
        ));
    }
    Ok(())
}

pub(super) fn bind_login(db: &Db, input: BindAccount) -> Result<Account> {
    let p = profile(db, &input.account_id)?;
    if !matches!(p.agent.as_str(), "codex" | "claude") {
        return Err(Error::invalid("This agent does not have a local sign-in"));
    }
    if p.auth != AccountAuth::Subscription {
        return Err(account_mismatch());
    }
    if input.connected {
        check_binding(db, &p.account_id, &p.agent)?;
        db.remember(NATIVE_LOGIN, &p.agent, &p.account_id)?;
    } else {
        unbind(db, &p)?;
    }
    account_view(db, p)
}

pub(crate) fn validate_native(db: &Db, id: &str, agent: &str) -> Result<()> {
    profile(db, id)?.check_identity(agent, AccountAuth::Subscription)?;
    if key_agent(db, id)?.is_some() || !native_bound(db, id, agent)? {
        return Err(account_mismatch());
    }
    Ok(())
}
