//! A shared profile can have an independently replicated portable key or a
//! device-local CLI binding. Public responses contain only status and metadata.

pub(crate) mod inspect;
mod native;
mod portable;
mod preferences;

#[cfg(test)]
mod tests;

use lil_code_protocol::{
    Account, Accounts, Ack, BindAccount, CredentialStatus, Empty, Grant, Preferences,
    RemoveAccount, SaveAccount, SetPreference,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    uid,
};

pub(crate) use native::{native_bound, validate_native};
pub(crate) use portable::{credential, key_agent};
pub(crate) use preferences::read_preferences;

const ACCOUNT: &str = "account";
const PREFERENCE: &str = "preference";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Profile {
    account_id: String,
    name: String,
    agent: String,
}

fn valid_id(id: &str) -> bool {
    Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
}

fn label(s: &str, max: usize) -> bool {
    if s.is_empty() || s.len() > max || s.trim() != s {
        return false;
    }
    !s.chars().any(|c| {
        c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
    })
}

fn agent_supported(s: &str) -> bool {
    matches!(s, "fake" | "codex" | "opencode" | "claude")
}

fn validate_profile(profile: &Profile) -> Result<()> {
    if !valid_id(&profile.account_id)
        || !agent_supported(&profile.agent)
        || !label(&profile.name, 120)
    {
        return Err(Error::invalid(
            "Choose a supported agent and a nonempty account name up to 120 bytes",
        ));
    }
    Ok(())
}

fn invalid_record() -> Error {
    Error::invalid("Invalid settings record")
}

/// A profile, its credential and a default may arrive in any order.
/// Validate each record independently before accepting it from a replica.
pub(crate) fn validate_record(kind: &str, id: &str, body: &str) -> Result<()> {
    match kind {
        PREFERENCE => preferences::validate_record(id, body),
        ACCOUNT => {
            if let Some(account_id) = id.strip_prefix(portable::KEY_PREFIX) {
                return portable::validate_record(account_id, body);
            }
            if !valid_id(id) {
                return Err(invalid_record());
            }
            if body == "null" {
                return Ok(());
            }
            let profile: Profile = serde_json::from_str(body).map_err(|_| invalid_record())?;
            if profile.account_id != id {
                return Err(invalid_record());
            }
            validate_profile(&profile)
        }
        _ => Err(invalid_record()),
    }
}

fn profile(db: &Db, id: &str) -> Result<Profile> {
    if !valid_id(id) {
        return Err(Error::invalid("Invalid accountId"));
    }
    db.get(ACCOUNT, id)
}

pub(crate) fn agent(db: &Db, id: &str) -> Result<String> {
    profile(db, id).map(|p| p.agent)
}

fn account_mismatch() -> Error {
    Error::conflict(
        "account_mismatch",
        "The selected account belongs to another agent",
    )
}

fn account_view(db: &Db, p: Profile) -> Result<Account> {
    let bound = native_bound(db, &p.account_id, &p.agent)?;
    let credential_status = match key_agent(db, &p.account_id)? {
        Some(_) if bound => CredentialStatus::CredentialConflict,
        None if bound => CredentialStatus::LocalLogin,
        Some(agent) if agent == p.agent => CredentialStatus::ApiKey,
        Some(_) => return Err(account_mismatch()),
        None if p.agent == "fake" => CredentialStatus::NotRequired,
        None => CredentialStatus::ReauthenticationRequired,
    };
    Ok(Account {
        account_id: p.account_id,
        name: p.name,
        provider: match p.agent.as_str() {
            "fake" => "fake",
            "claude" => "anthropic",
            _ => "openai",
        }
        .into(),
        agent: p.agent,
        credential_status,
    })
}

fn profiles(db: &Db) -> Result<Vec<Profile>> {
    // Project only profile rows. Never deserialize credentials to build this list.
    let mut query = db.conn.prepare(
        "SELECT body FROM records
         WHERE kind = 'account' AND id NOT GLOB 'credential:*' AND body != 'null'",
    )?;
    let rows = query.query_map([], |row| row.get::<_, String>(0))?;
    let mut all = rows
        .map(|row| Ok(serde_json::from_str::<Profile>(&row?)?))
        .collect::<Result<Vec<_>>>()?;
    all.sort_by(|a, b| (&a.name, &a.account_id).cmp(&(&b.name, &b.account_id)));
    Ok(all)
}

fn write_profile(db: &Db, profile: &Profile) -> Result<()> {
    let name = profile.name.to_lowercase();
    if profiles(db)?.iter().any(|other| {
        other.agent == profile.agent
            && other.account_id != profile.account_id
            && other.name.to_lowercase() == name
    }) {
        return Err(Error::conflict(
            "duplicate_account",
            "This agent already has an account with that name",
        ));
    }
    db.put(ACCOUNT, &profile.account_id, profile)
}

fn save(db: &Db, mut input: SaveAccount) -> Result<Account> {
    let key = portable::take_key(db, &mut input)?;
    let existing = input
        .account_id
        .as_deref()
        .map(|id| profile(db, id))
        .transpose()?;
    if existing.as_ref().is_some_and(|p| p.agent != input.agent) {
        return Err(account_mismatch());
    }
    let profile = Profile {
        account_id: input.account_id.unwrap_or_else(uid),
        agent: input.agent,
        name: input.name,
    };
    validate_profile(&profile)?;
    // Preserve independent revisions for renames and credential changes.
    if existing.as_ref().is_none_or(|p| p.name != profile.name) {
        write_profile(db, &profile)?;
    }
    if key.is_some() || input.clear_credential {
        portable::write(db, &profile.account_id, key)?;
    }
    account_view(db, profile)
}

fn remove(db: &Db, id: &str) -> Result<()> {
    native::unbind(db, &profile(db, id)?)?;
    db.put(ACCOUNT, id, &())?;
    portable::write(db, id, None)?;
    preferences::clear_default(db, id)
}

// A project grant only covers that project's records. Group metadata
// requires an unrestricted read grant even though it excludes credentials.
fn group_read(grant: &Grant) -> Result<()> {
    if grant.project_id.is_some() || !grant.allows("read") {
        return Err(Error::forbidden());
    }
    Ok(())
}

impl Call<'_> {
    pub(crate) fn bind_account(&mut self, p: BindAccount) -> Result<Account> {
        let account = native::bind_login(self.db, p)?;
        self.changed = Some(Change::Refresh);
        Ok(account)
    }

    pub(crate) fn save_account(&mut self, p: SaveAccount) -> Result<Account> {
        let account = save(self.db, p)?;
        self.changed = Some(Change::Refresh);
        Ok(account)
    }

    pub(crate) fn remove_account(&mut self, p: RemoveAccount) -> Result<Ack> {
        remove(self.db, &p.account_id)?;
        self.changed = Some(Change::Refresh);
        Ok(Ack { ok: true })
    }

    pub(crate) fn accounts(&self, _: Empty) -> Result<Accounts> {
        group_read(self.grant)?;
        let accounts = profiles(self.db)?
            .into_iter()
            .map(|p| account_view(self.db, p))
            .collect::<Result<_>>()?;
        Ok(Accounts { accounts })
    }

    pub(crate) fn preferences(&self, _: Empty) -> Result<Preferences> {
        group_read(self.grant)?;
        read_preferences(self.db)
    }

    pub(crate) fn set_preference(&mut self, p: SetPreference) -> Result<Preferences> {
        let prefs = preferences::set(self.db, p)?;
        self.changed = Some(Change::Refresh);
        Ok(prefs)
    }
}
