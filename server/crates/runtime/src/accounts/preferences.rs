//! Each preference is a separate shared record. A reset tombstones just
//! that key, so unrelated edits on offline devices remain independent.

use miso_protocol::{Preferences, SetPreference};
use miso_store::kinds;
use serde::{Deserialize, Serialize};

use super::{agent_supported, invalid_record, label, profile, valid_id};
use crate::{
    db::Db,
    error::{Error, Result},
};

const PREFERENCE: kinds::Shared<Preference> = kinds::Shared::new(kinds::wire::PREFERENCE);
const SHORTCUT_PREFIX: &str = "shortcut.";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    key: String,
    value: String,
}

pub(super) fn validate_preference(key: &str, value: Option<&str>) -> Result<()> {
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

pub(super) fn validate_record(id: &str, body: &str) -> Result<()> {
    if body == "null" {
        return validate_preference(id, None);
    }
    let p: Preference = serde_json::from_str(body).map_err(|_| invalid_record())?;
    if p.key != id {
        return Err(invalid_record());
    }
    validate_preference(id, Some(&p.value))
}

pub(super) fn clear_default(db: &Db, id: &str) -> Result<()> {
    match db.read(PREFERENCE, "defaultAccountId") {
        Ok(p) if p.value == id => db.tombstone(PREFERENCE, "defaultAccountId"),
        Err(e) if e.code != "not_found" => Err(e),
        _ => Ok(()),
    }
}

pub(crate) fn read_preferences(db: &Db) -> Result<Preferences> {
    let mut prefs = Preferences {
        theme: "system".into(),
        default_agent: None,
        default_model: None,
        default_account_id: None,
        shortcuts: Default::default(),
    };
    for p in db.list(PREFERENCE)? {
        match p.key.as_str() {
            "theme" => prefs.theme = p.value,
            "defaultAgent" => prefs.default_agent = Some(p.value),
            "defaultModel" => prefs.default_model = Some(p.value),
            "defaultAccountId" => match profile(db, &p.value) {
                Ok(_) => prefs.default_account_id = Some(p.value),
                Err(e) if e.code == "not_found" => {}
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

pub(super) fn set(db: &Db, p: SetPreference) -> Result<Preferences> {
    validate_preference(&p.key, p.value.as_deref())?;
    if let ("defaultAccountId", Some(id)) = (p.key.as_str(), p.value.as_deref()) {
        profile(db, id)?;
    }
    let value = p.value.map(|value| Preference {
        key: p.key.clone(),
        value,
    });
    match value {
        Some(value) => db.write(PREFERENCE, &p.key, &value)?,
        None => db.tombstone(PREFERENCE, &p.key)?,
    }
    read_preferences(db)
}
