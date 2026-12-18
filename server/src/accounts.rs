//! Full devices share named profiles and portable API keys through the
//! encrypted record store. Independent records keep an offline rename from
//! undoing a credential rotation. A provider login cache is never imported.
use crate::{
    Change,
    api::Call,
    db::Db,
    error::{Error, Result},
    uid,
};
use lil_code_protocol::{
    Account, Accounts, Ack, BindAccount, CredentialStatus, Empty, Grant, Preferences,
    RemoveAccount, SaveAccount, SetPreference,
};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const ACCOUNT: &str = "account";
const PREFERENCE: &str = "preference";
const KEY_PREFIX: &str = "credential:";
const SHORTCUT_PREFIX: &str = "shortcut.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Profile {
    account_id: String,
    name: String,
    agent: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiKey {
    agent: String,
    credential: String,
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        self.credential.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    key: String,
    value: String,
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

fn validate_key(key: &ApiKey) -> Result<()> {
    if key.agent == "claude" {
        return Err(Error::invalid("Claude Code requires a local CLI sign-in"));
    }
    if !agent_supported(&key.agent)
        || key.credential.is_empty()
        || key.credential.len() > 4096
        || !key.credential.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Error::invalid(
            "Expected one portable API key without spaces or line breaks",
        ));
    }
    Ok(())
}

fn validate_preference(key: &str, value: Option<&str>) -> Result<()> {
    let valid = match key {
        "theme" => value.is_none_or(|s| matches!(s, "system" | "light" | "dark")),
        "defaultAgent" => value.is_none_or(agent_supported),
        "defaultAccountId" => value.is_none_or(valid_id),
        "defaultModel" => value.is_none_or(|s| label(s, 128) && !s.contains(char::is_whitespace)),
        _ => key.strip_prefix(SHORTCUT_PREFIX).is_some_and(|action| {
            action.len() <= 96
                && action.starts_with(|c: char| c.is_ascii_alphanumeric())
                && action
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
                && value.is_none_or(|s| label(s, 96))
        }),
    };
    if !valid {
        return Err(Error::invalid("Unsupported preference key or value"));
    }
    Ok(())
}

/// Replica input is untrusted until its shape and key have been checked.
/// A credential, its profile and a default may arrive in any order.
pub(crate) fn validate_record(kind: &str, id: &str, body: &str) -> Result<()> {
    let malformed = || Error::invalid("Invalid settings record");
    match kind {
        ACCOUNT if id.starts_with(KEY_PREFIX) && valid_id(&id[KEY_PREFIX.len()..]) => {
            if body == "null" {
                return Ok(());
            }
            let key: ApiKey = serde_json::from_str(body).map_err(|_| malformed())?;
            validate_key(&key)
        }
        ACCOUNT if valid_id(id) => {
            if body == "null" {
                return Ok(());
            }
            let profile: Profile = serde_json::from_str(body).map_err(|_| malformed())?;
            if profile.account_id != id {
                return Err(malformed());
            }
            validate_profile(&profile)
        }
        PREFERENCE => {
            if body == "null" {
                return validate_preference(id, None);
            }
            let p: Preference = serde_json::from_str(body).map_err(|_| malformed())?;
            if p.key != id {
                return Err(malformed());
            }
            validate_preference(id, Some(&p.value))
        }
        _ => Err(malformed()),
    }
}

fn key_id(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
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

/// Only the server's matching adapter may request a credential. Neither
/// secret material nor the value's fingerprint is part of a public reply.
pub(crate) fn credential(db: &Db, account_id: &str, agent: &str) -> Result<Zeroizing<String>> {
    if profile(db, account_id)?.agent != agent {
        return Err(account_mismatch());
    }
    if agent == "claude" {
        return Err(Error::conflict(
            "reauth_required",
            "Bind this device's Claude Code sign-in first",
        ));
    }
    let mut key = match db.get::<ApiKey>(ACCOUNT, &key_id(account_id)) {
        Ok(key) => key,
        Err(e) if e.1 == "not_found" => {
            return Err(Error::conflict(
                "reauth_required",
                "Supply an authorized OpenAI API key for this account. Provider sessions stay local.",
            ));
        }
        Err(e) => return Err(e),
    };
    if key.agent != agent {
        return Err(account_mismatch());
    }
    validate_key(&key)?;
    Ok(Zeroizing::new(std::mem::take(&mut key.credential)))
}

/// A binding points at the local CLI's managed login, never at a token. The
/// CLI currently has one active login per provider on this device.
pub(crate) fn native_bound(db: &Db, account_id: &str, agent: &str) -> Result<bool> {
    Ok(db.local::<String>("nativeLogin", agent)?.as_deref() == Some(account_id))
}

fn native_supported(provider: &str) -> bool {
    matches!(provider, "codex" | "claude")
}

fn unbind(db: &Db, profile: &Profile) -> Result<()> {
    if native_bound(db, &profile.account_id, &profile.agent)? {
        db.conn.execute(
            "DELETE FROM private WHERE kind='nativeLogin' AND id=?",
            [&profile.agent],
        )?;
    }
    Ok(())
}

fn bind_login(db: &Db, input: BindAccount) -> Result<Account> {
    let p = profile(db, &input.account_id)?;
    if !native_supported(&p.agent) {
        return Err(Error::invalid("This agent does not have a local sign-in"));
    }
    if input.connected {
        if key_agent(db, &p.account_id)?.is_some() {
            return Err(Error::conflict(
                "account_mismatch",
                "Use a separate named account without a portable key",
            ));
        }
        if let Some(other) = db.local::<String>("nativeLogin", &p.agent)?
            && other != p.account_id
            && db.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id=? AND body!='null')",
                [&other],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Err(Error::conflict("login_in_use","Disconnect the previously bound account first"));
        }
        db.remember("nativeLogin", &p.agent, &p.account_id)?;
    } else {
        unbind(db, &p)?;
    }
    account_view(db, p)
}

pub(crate) fn key_agent(db: &Db, id: &str) -> Result<Option<String>> {
    // Only read the agent from the credential row. No key belongs in a
    // response buffer, even when a different peer rotated it recently.
    Ok(db.conn.query_row(
        "SELECT json_extract(body,'$.agent') FROM records WHERE kind='account' AND id=? AND body!='null'",
        [key_id(id)], |row|row.get(0)
    ).optional()?)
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
    let mut query=db.conn.prepare(
        "SELECT body FROM records WHERE kind='account' AND id NOT GLOB 'credential:*' AND body!='null'"
    )?;
    let rows = query.query_map([], |r| r.get::<_, String>(0))?;
    let mut all = rows
        .map(|row| Ok(serde_json::from_str::<Profile>(&row?)?))
        .collect::<Result<Vec<_>>>()?;
    all.sort_by(|a, b| (&a.name, &a.account_id).cmp(&(&b.name, &b.account_id)));
    Ok(all)
}

fn save(db: &Db, mut input: SaveAccount) -> Result<Account> {
    let key = input.credential.take().map(|credential| ApiKey {
        credential,
        agent: input.agent.clone(),
    });
    if let Some(key) = &key {
        if input.clear_credential {
            return Err(Error::invalid("Choose credential or clearCredential"));
        }
        validate_key(key)?;
        if let Some(id) = input.account_id.as_deref()
            && native_bound(db, id, &input.agent)?
        {
            return Err(Error::conflict(
                "account_mismatch",
                "Disconnect the local login before adding a key",
            ));
        }
    }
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
    if existing.as_ref().is_none_or(|p| p.name != profile.name) {
        let name = profile.name.to_lowercase();
        if profiles(db)?.iter().any(|p| {
            p.agent == profile.agent
                && p.account_id != profile.account_id
                && p.name.to_lowercase() == name
        }) {
            return Err(Error::conflict(
                "duplicate_account",
                "This agent already has an account with that name",
            ));
        }
        db.put(ACCOUNT, &profile.account_id, &profile)?;
    }
    if key.is_some() || input.clear_credential {
        db.put(ACCOUNT, &key_id(&profile.account_id), &key)?;
    }
    account_view(db, profile)
}

fn remove(db: &Db, id: &str) -> Result<()> {
    unbind(db, &profile(db, id)?)?;
    // Keep tombstones so an offline peer can learn about both removals.
    db.put(ACCOUNT, id, &())?;
    db.put(ACCOUNT, &key_id(id), &())?;
    match db.get::<Preference>(PREFERENCE, "defaultAccountId") {
        Ok(p) if p.value == id => db.put(PREFERENCE, "defaultAccountId", &())?,
        Err(e) if e.1 != "not_found" => return Err(e),
        _ => {}
    }
    Ok(())
}

pub(crate) fn read_preferences(db: &Db) -> Result<Preferences> {
    let mut prefs = Preferences {
        theme: "system".into(),
        default_agent: None,
        default_model: None,
        default_account_id: None,
        shortcuts: Default::default(),
    };
    for p in db.list::<Preference>(PREFERENCE)? {
        match p.key.as_str() {
            "theme" => prefs.theme = p.value,
            "defaultAgent" => prefs.default_agent = Some(p.value),
            "defaultModel" => prefs.default_model = Some(p.value),
            "defaultAccountId" => match profile(db, &p.value) {
                Ok(_) => prefs.default_account_id = Some(p.value),
                Err(e) if e.1 == "not_found" => {}
                Err(e) => return Err(e),
            },
            _ => {
                if let Some(action) = p.key.strip_prefix(SHORTCUT_PREFIX) {
                    prefs.shortcuts.insert(action.to_owned(), p.value);
                }
            }
        }
    }
    Ok(prefs)
}

fn set(db: &Db, p: SetPreference) -> Result<Preferences> {
    validate_preference(&p.key, p.value.as_deref())?;
    if let ("defaultAccountId", Some(id)) = (p.key.as_str(), p.value.as_deref()) {
        profile(db, id)?;
    }
    let value = p.value.map(|value| Preference {
        key: p.key.clone(),
        value,
    });
    db.put(PREFERENCE, &p.key, &value)?;
    read_preferences(db)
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
        let account = bind_login(self.db, p)?;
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
        let prefs = set(self.db, p)?;
        self.changed = Some(Change::Refresh);
        Ok(prefs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replica;
    use serde_json::json;

    const PASSPHRASE: &str = "synthetic-test-profile";
    const MARKER: &str = "fixture-only-never-a-provider-key";

    fn account(name: &str, id: Option<&str>, key: Option<&str>) -> SaveAccount {
        SaveAccount {
            request_id: uid(),
            account_id: id.map(String::from),
            name: name.into(),
            agent: "codex".into(),
            credential: key.map(String::from),
            clear_credential: false,
        }
    }

    fn setting(key: &str, value: Option<&str>) -> SetPreference {
        SetPreference {
            request_id: uid(),
            key: key.into(),
            value: value.map(String::from),
        }
    }

    fn transfer(from: &Db, to: &Db) {
        let allowed = replica::Authority {
            founder: &from.id(),
            active: [from.id(), to.id()].into_iter().collect(),
            removed: &Default::default(),
        };
        let batch = replica::export_allowed(from, 0, &allowed).unwrap();
        assert!(!batch.more);
        let tx = to.conn.unchecked_transaction().unwrap();
        replica::apply(to, batch, &allowed).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn project_grants_cannot_list_group_settings_or_accounts() {
        let mut grant = Grant {
            client_id: uid(),
            scopes: vec!["read".into()],
            project_id: Some(uid()),
            account_id: None,
        };
        assert!(matches!(group_read(&grant),Err(e) if e.1=="forbidden"));
        grant.project_id = None;
        group_read(&grant).unwrap();
        grant.scopes = vec!["run".into()];
        assert!(group_read(&grant).is_err());
        grant.scopes = vec!["admin".into()];
        group_read(&grant).unwrap();
    }

    #[test]
    fn account_remains_private_and_survives_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile");
        let db = Db::open(&path, PASSPHRASE).unwrap();
        let saved = save(&db, account("Work", None, Some(MARKER))).unwrap();
        let public = serde_json::to_value(&saved).unwrap();
        assert_eq!(public["credentialStatus"], "apiKey");
        assert!(!public.to_string().contains(MARKER));
        assert!(!public.as_object().unwrap().contains_key("credential"));
        let id = &saved.account_id;
        assert!(matches!(credential(&db,id,"opencode"),Err(e) if e.1=="account_mismatch"));
        assert!(matches!(save(&db,account("work",None,None)),Err(e) if e.1=="duplicate_account"));
        for path in std::fs::read_dir(&path).unwrap() {
            let bytes = std::fs::read(path.unwrap().path()).unwrap();
            assert!(!bytes.windows(MARKER.len()).any(|w| w == MARKER.as_bytes()));
        }
        drop(db);
        let db = Db::open(&path, PASSPHRASE).unwrap();
        assert!(credential(&db, id, "codex").unwrap().as_str() == MARKER);
        let mut clear = account("Work", Some(id), None);
        clear.clear_credential = true;
        let cleared = save(&db, clear).unwrap();
        assert!(matches!(
            cleared.credential_status,
            CredentialStatus::ReauthenticationRequired
        ));
        assert!(matches!(credential(&db,id,"codex"),Err(e) if e.1=="reauth_required"));
        assert_eq!(profiles(&db).unwrap().len(), 1);
        set(&db, setting("defaultAccountId", Some(id))).unwrap();
        remove(&db, id).unwrap();
        assert!(profiles(&db).unwrap().is_empty());
        assert!(read_preferences(&db).unwrap().default_account_id.is_none());
    }

    #[test]
    fn paired_accounts_and_preferences_merge_offline() {
        let dir = tempfile::tempdir().unwrap();
        let a = Db::open(&dir.path().join("a"), PASSPHRASE).unwrap();
        let b = Db::open(&dir.path().join("b"), PASSPHRASE).unwrap();
        let id = save(&a, account("Work", None, Some(MARKER)))
            .unwrap()
            .account_id;
        transfer(&a, &b);
        assert!(credential(&b, &id, "codex").unwrap().as_str() == MARKER);

        // A rotates a key while B renames that account offline.
        save(&a, account("Work", Some(&id), Some("replacement"))).unwrap();
        set(&a, setting("theme", Some("dark"))).unwrap();
        set(&a, setting("shortcut.stop", Some("Esc"))).unwrap();
        save(&b, account("Company", Some(&id), None)).unwrap();
        set(&b, setting("defaultAgent", Some("codex"))).unwrap();
        set(&b, setting("defaultModel", Some("test-model"))).unwrap();
        set(&b, setting("defaultAccountId", Some(&id))).unwrap();
        set(&b, setting("shortcut.run", Some("Enter"))).unwrap();
        let new_id = save(&b, account("Personal", None, Some(MARKER)))
            .unwrap()
            .account_id;
        transfer(&a, &b);
        transfer(&b, &a);
        for db in [&a, &b] {
            assert_eq!(profile(db, &id).unwrap().name, "Company");
            assert!(credential(db, &id, "codex").unwrap().as_str() == "replacement");
            assert!(credential(db, &new_id, "codex").unwrap().as_str() == MARKER);
            let prefs = read_preferences(db).unwrap();
            assert_eq!(prefs.theme, "dark");
            assert_eq!(prefs.default_agent.as_deref(), Some("codex"));
            assert_eq!(prefs.default_model.as_deref(), Some("test-model"));
            assert_eq!(prefs.default_account_id.as_ref(), Some(&id));
            assert_eq!(prefs.shortcuts["stop"], "Esc");
            assert_eq!(prefs.shortcuts["run"], "Enter");
        }

        set(&a, setting("shortcut.run", None)).unwrap();
        remove(&a, &id).unwrap();
        transfer(&a, &b);
        assert!(credential(&b, &id, "codex").is_err());
        assert_eq!(profiles(&b).unwrap().len(), 1);
        let prefs = read_preferences(&b).unwrap();
        assert!(prefs.default_account_id.is_none());
        assert!(!prefs.shortcuts.contains_key("run"));
        assert_eq!(prefs.shortcuts["stop"], "Esc");
        assert!(matches!(b.get::<ApiKey>(ACCOUNT,&key_id(&id)),Err(e) if e.1=="not_found"));
    }

    #[test]
    fn malformed_settings_and_credential_shapes_fail_closed() {
        let id = uid();
        assert!(
            serde_json::from_value::<SetPreference>(json!({"requestId":"r","key":"theme"}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<SetPreference>(
                json!({"requestId":"r","key":"theme","value":null})
            )
            .is_ok()
        );
        for (key, value) in [
            ("unknown", "x"),
            ("theme", "x"),
            ("shortcut.", "x"),
            ("shortcut.stop", "\n"),
            ("defaultAgent", "unknown"),
            ("defaultAccountId", "x"),
        ] {
            assert!(validate_preference(key, Some(value)).is_err());
        }
        let key = key_id(&id);
        let secret = json!({"agent":"codex","credential":MARKER}).to_string();
        assert!(validate_record(ACCOUNT, &key, &secret).is_ok());
        assert!(validate_record(ACCOUNT, &key, "null").is_ok());
        assert!(validate_record(ACCOUNT, &id, &secret).is_err());
        assert!(validate_record(ACCOUNT, "credential:bad", "null").is_err());
        assert!(
            validate_record(
                PREFERENCE,
                "theme",
                r#"{"key":"defaultModel","value":"dark"}"#
            )
            .is_err()
        );
        for name in ["", "   ", "one\ntwo", "\u{202e}Work", " Work "] {
            let body = json!({"name":name,"accountId":id,"agent":"codex"}).to_string();
            assert!(validate_record(ACCOUNT, &id, &body).is_err());
        }
        for text in ["", "bad\rkey", "has space"] {
            let body = json!({"agent":"codex","credential":text}).to_string();
            assert!(validate_record(ACCOUNT, &key, &body).is_err());
        }
    }
}
