//! Portable keys replicate separately from profile names. All reads of key
//! material and validation of key records are confined to this module.

use miso_protocol::{AccountAuth, SaveAccount};
use miso_store::kinds;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    ACCOUNT, account_mismatch, agent_supported, invalid_record, native_bound, profile,
    record_object, valid_id,
};
use crate::{
    db::Db,
    error::{Error, Result},
};

pub(super) const CREDENTIAL: kinds::Shared<ApiKey> = kinds::Shared::new(ACCOUNT);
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

pub(super) fn validate_record(
    db: &Db,
    account_id: &str,
    body: &str,
    page_profile: Option<&str>,
) -> Result<()> {
    if !valid_id(account_id) {
        return Err(invalid_record());
    }
    if body == "null" {
        return Ok(());
    }
    let key: ApiKey = record_object(body)?;
    validate_key(&key)?;
    let owner = match page_profile {
        Some("null") => return Ok(()), // Removal discards the key.
        Some(body) => record_object(body)?,
        None if db.account_exists(account_id)? => profile(db, account_id)?,
        None => return Ok(()), // Cross-check when the profile arrives.
    };
    if !owner.accepts_key(&key.agent) {
        return Err(account_mismatch());
    }
    Ok(())
}

/// Move the secret into a zeroizing owner before checking for errors.
/// Omission preserves the current key unless the caller explicitly clears it.
pub(super) fn take_key(input: &mut SaveAccount) -> Result<Option<ApiKey>> {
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
    Ok(Some(key))
}

/// None writes a replicated tombstone.
pub(super) fn write(db: &Db, id: &str, key: Option<ApiKey>) -> Result<()> {
    let id = key_id(id);
    match key {
        Some(key) => db.write(CREDENTIAL, &id, &key),
        None => db.tombstone(CREDENTIAL, &id),
    }
}

/// Read only the agent name, so listing and inspection never load key material.
pub(crate) fn key_agent(db: &Db, id: &str) -> Result<Option<String>> {
    db.credential_agent(&key_id(id))
}

/// Only the server's matching adapter may request a credential. Neither
/// secret material nor the value's fingerprint is part of a public reply.
pub(crate) fn credential(db: &Db, account_id: &str, agent: &str) -> Result<Zeroizing<String>> {
    let account = profile(db, account_id)?;
    if account.agent != agent {
        return Err(account_mismatch());
    }
    if account.auth == AccountAuth::Subscription {
        return Err(Error::conflict(
            "reauth_required",
            "Connect this account's subscription sign-in on the execution machine",
        ));
    }
    if native_bound(db, account_id, agent)? {
        return Err(account_mismatch());
    }
    let mut key = match db.read(CREDENTIAL, &key_id(account_id)) {
        Ok(key) => key,
        Err(e) if e.code == "not_found" => {
            return Err(Error::conflict(
                "reauth_required",
                if super::uses_gemini_api(agent) {
                    "Supply an authorized Gemini API key for this separately billed account"
                } else {
                    "Supply an authorized OpenAI API key for this separately billed account"
                },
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
