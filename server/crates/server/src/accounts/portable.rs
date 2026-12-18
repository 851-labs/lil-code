//! Portable keys replicate separately from profile names. All reads of key
//! material and validation of key records are confined to this module.

use lil_code_protocol::SaveAccount;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    ACCOUNT, account_mismatch, agent_supported, invalid_record, native_bound, profile, valid_id,
};
use crate::{
    db::Db,
    error::{Error, Result},
};

pub(super) const KEY_PREFIX: &str = "credential:";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApiKey {
    agent: String,
    credential: String,
}

impl Drop for ApiKey {
    fn drop(&mut self) {
        self.credential.zeroize();
    }
}

pub(super) fn key_id(id: &str) -> String {
    format!("{KEY_PREFIX}{id}")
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

pub(super) fn validate_record(account_id: &str, body: &str) -> Result<()> {
    if !valid_id(account_id) {
        return Err(invalid_record());
    }
    if body == "null" {
        return Ok(());
    }
    let key: ApiKey = serde_json::from_str(body).map_err(|_| invalid_record())?;
    validate_key(&key)
}

/// Move the secret into a zeroizing owner before checking for errors.
/// Omission preserves the current key unless the caller explicitly clears it.
pub(super) fn take_key(db: &Db, input: &mut SaveAccount) -> Result<Option<ApiKey>> {
    let Some(credential) = input.credential.take() else {
        return Ok(None);
    };
    let key = ApiKey {
        credential,
        agent: input.agent.clone(),
    };
    if input.clear_credential {
        return Err(Error::invalid("Choose credential or clearCredential"));
    }
    validate_key(&key)?;
    if let Some(id) = input.account_id.as_deref()
        && native_bound(db, id, &input.agent)?
    {
        return Err(Error::conflict(
            "account_mismatch",
            "Disconnect the local login before adding a key",
        ));
    }
    Ok(Some(key))
}

/// None writes a replicated tombstone.
pub(super) fn write(db: &Db, id: &str, key: Option<ApiKey>) -> Result<()> {
    db.put(ACCOUNT, &key_id(id), &key)
}

/// Read only the agent name, so listing and inspection never load key material.
pub(crate) fn key_agent(db: &Db, id: &str) -> Result<Option<String>> {
    let agent = db
        .conn
        .query_row(
            "SELECT json_extract(body, '$.agent') FROM records
             WHERE kind = 'account' AND id = ? AND body != 'null'",
            [key_id(id)],
            |row| row.get(0),
        )
        .optional()?;
    Ok(agent)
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
        Err(e) if e.code == "not_found" => {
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
