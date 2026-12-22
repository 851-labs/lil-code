//! A named account fixes its agent and billing method when created. Names
//! and portable keys replicate independently. Native sign-ins stay local.

pub(crate) mod inspect;
mod native;
mod portable;
mod preferences;

#[cfg(test)]
mod tests;

use lil_code_protocol::{
    Account, AccountAuth, Accounts, Ack, BindAccount, CredentialStatus, Grant, Preferences,
    RemoveAccount, SaveAccount, SetPreference,
};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, IntoDeserializer},
};
use uuid::Uuid;

use crate::{
    Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
    uid,
};

#[cfg(target_os = "linux")]
pub(crate) use native::check_binding;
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
    #[serde(deserialize_with = "auth_name")]
    auth: AccountAuth,
}

fn auth_name<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<AccountAuth, D::Error> {
    AccountAuth::deserialize(String::deserialize(d)?.into_deserializer())
}

impl Profile {
    fn accepts_key(&self, agent: &str) -> bool {
        self.agent == agent && (self.auth == AccountAuth::ApiKey || agent == "fake")
    }

    fn check_identity(&self, agent: &str, auth: AccountAuth) -> Result<()> {
        if self.agent != agent || self.auth != auth {
            return Err(account_mismatch());
        }
        Ok(())
    }

    fn status(&self, db: &Db) -> Result<CredentialStatus> {
        let bound = native_bound(db, &self.account_id, &self.agent)?;
        let key = key_agent(db, &self.account_id)?;
        if key.as_deref().is_some_and(|agent| agent != self.agent) {
            return Err(account_mismatch());
        }
        // Never fall back to another method if a binding or key conflicts.
        Ok(match (self.auth, bound, key.is_some()) {
            (AccountAuth::Subscription, true, false) => CredentialStatus::LocalLogin,
            (AccountAuth::ApiKey | AccountAuth::None, false, true) => CredentialStatus::ApiKey,
            (AccountAuth::None, false, false) => CredentialStatus::NotRequired,
            (_, false, false) => CredentialStatus::ReauthenticationRequired,
            _ => CredentialStatus::CredentialConflict,
        })
    }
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

pub(crate) fn uses_gemini_api(agent: &str) -> bool {
    matches!(agent, "gemini" | "antigravity")
}

fn agent_supported(s: &str) -> bool {
    matches!(s, "fake" | "codex" | "opencode" | "claude") || uses_gemini_api(s)
}

fn validate_profile(profile: &Profile) -> Result<()> {
    if !valid_id(&profile.account_id) || !label(&profile.name, 120) {
        return Err(Error::invalid(
            "Choose a nonempty account name up to 120 bytes",
        ));
    }
    match (profile.agent.as_str(), profile.auth) {
        ("codex" | "claude", AccountAuth::Subscription)
        | ("codex" | "opencode" | "gemini" | "antigravity", AccountAuth::ApiKey)
        | ("fake", AccountAuth::None) => Ok(()),
        _ => Err(Error::invalid(
            "Unsupported agent and authentication method",
        )),
    }
}

fn invalid_record() -> Error {
    Error::invalid("Invalid settings record")
}

// Serde also accepts positional arrays for structs. SQLite projects account
// and credential fields by name, so signed records must be JSON objects.
fn record_object<T: DeserializeOwned>(body: &str) -> Result<T> {
    if !body.trim_start().starts_with('{') {
        return Err(invalid_record());
    }
    serde_json::from_str(body).map_err(|_| invalid_record())
}

/// Either row may arrive first. Check the other row in the signed page or
/// local store before admitting a profile or key. Never change a known ID's
/// agent or billing method, even when the new version has a higher timestamp.
pub(crate) fn validate_record(
    db: &Db,
    kind: &str,
    id: &str,
    body: &str,
    page_profile: Option<&str>,
) -> Result<()> {
    match kind {
        PREFERENCE => preferences::validate_record(id, body),
        ACCOUNT => {
            if let Some(account_id) = id.strip_prefix(portable::KEY_PREFIX) {
                return portable::validate_record(db, account_id, body, page_profile);
            }
            if !valid_id(id) {
                return Err(invalid_record());
            }
            if body == "null" {
                return Ok(());
            }
            let incoming: Profile = record_object(body)?;
            if incoming.account_id != id {
                return Err(invalid_record());
            }
            validate_profile(&incoming)?;
            if db.account_exists(id)? {
                profile(db, id)?.check_identity(&incoming.agent, incoming.auth)?;
            }
            if key_agent(db, id)?.is_some_and(|agent| !incoming.accepts_key(&agent)) {
                return Err(account_mismatch());
            }
            Ok(())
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

pub(crate) fn auth(db: &Db, id: &str) -> Result<AccountAuth> {
    profile(db, id).map(|p| p.auth)
}

pub(crate) fn account_mismatch() -> Error {
    Error::conflict(
        "account_mismatch",
        "Choose a separate account for a different agent or billing method",
    )
}

fn account_view(db: &Db, p: Profile) -> Result<Account> {
    let credential_status = p.status(db)?;
    Ok(Account {
        account_id: p.account_id,
        name: p.name,
        provider: match p.agent.as_str() {
            "fake" => "fake",
            "claude" => "anthropic",
            "gemini" | "antigravity" => "google",
            _ => "openai",
        }
        .into(),
        agent: p.agent,
        auth: p.auth,
        credential_status,
    })
}

fn profiles(db: &Db) -> Result<Vec<Profile>> {
    let mut all = db.account_profiles::<Profile>()?;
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
    let key = portable::take_key(&mut input)?;
    let existing = input
        .account_id
        .as_deref()
        .map(|id| profile(db, id))
        .transpose()?;
    let auth = match &existing {
        Some(profile) => {
            profile.check_identity(&input.agent, input.auth.unwrap_or(profile.auth))?;
            if key.is_some() && !profile.accepts_key(&input.agent) {
                return Err(account_mismatch());
            }
            profile.auth
        }
        None if uses_gemini_api(&input.agent) => input.auth.ok_or_else(|| {
            Error::invalid("Explicitly choose apiKey for this separately billed account")
        })?,
        None => input.auth.unwrap_or(match input.agent.as_str() {
            "fake" => AccountAuth::None,
            "opencode" => AccountAuth::ApiKey,
            "codex" if key.is_some() => AccountAuth::ApiKey,
            _ => AccountAuth::Subscription,
        }),
    };
    let profile = Profile {
        account_id: input.account_id.unwrap_or_else(uid),
        agent: input.agent,
        name: input.name,
        auth,
    };
    validate_profile(&profile)?;
    if key.is_some() || input.clear_credential {
        if !profile.accepts_key(&profile.agent) {
            return Err(Error::invalid("A subscription cannot use an API key"));
        }
        if native_bound(db, &profile.account_id, &profile.agent)? {
            return Err(account_mismatch());
        }
    }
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
    if !grant.unrestricted() || !grant.allows("read") {
        return Err(Error::forbidden());
    }
    Ok(())
}

pub(crate) fn bind_account(db: &Db, input: BindAccount) -> Result<Pending<Account>> {
    let account = native::bind_login(db, input)?;
    Ok(Pending::new(account)
        .authority_changed()
        .notify(Change::Refresh))
}

pub(crate) fn save_account(db: &Db, input: SaveAccount) -> Result<Pending<Account>> {
    let account = save(db, input)?;
    Ok(Pending::new(account)
        .authority_changed()
        .notify(Change::Refresh))
}

pub(crate) fn remove_account(db: &Db, input: RemoveAccount) -> Result<Pending<Ack>> {
    remove(db, &input.account_id)?;
    Ok(Pending::new(Ack { ok: true })
        .authority_changed()
        .notify(Change::Refresh))
}

pub(crate) fn list(db: &Db, grant: &Grant) -> Result<Accounts> {
    group_read(grant)?;
    let accounts = profiles(db)?
        .into_iter()
        .map(|profile| account_view(db, profile))
        .collect::<Result<_>>()?;
    Ok(Accounts { accounts })
}

pub(crate) fn preferences(db: &Db, grant: &Grant) -> Result<Preferences> {
    group_read(grant)?;
    read_preferences(db)
}

pub(crate) fn set_preference(db: &Db, input: SetPreference) -> Result<Pending<Preferences>> {
    let prefs = preferences::set(db, input)?;
    Ok(Pending::new(prefs).notify(Change::Refresh))
}
