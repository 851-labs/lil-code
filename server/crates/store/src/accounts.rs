//! Narrow projections for account metadata. Keys are separate signed rows.
//! Neither listing nor inspection should deserialize a credential.

use crate::{
    Db, Result, SqlResult,
    kinds::{Shared, wire},
};
use rusqlite::{OptionalExtension, params};
use serde::de::DeserializeOwned;

impl Db {
    /// Decode only live profile metadata, excluding all credential rows.
    pub fn account_profiles<T: DeserializeOwned>(&self, key: Shared<T>) -> Result<Vec<T>> {
        if key.name() != wire::ACCOUNT {
            return Err(crate::Error::internal());
        }
        let mut query = self.conn.prepare("SELECT body FROM account").safe()?;
        let rows = query.query_map([], |r| r.get::<_, String>(0)).safe()?;
        rows.map(|row| Ok(serde_json::from_str(&row.safe()?)?))
            .collect()
    }

    /// Check for a live record without reading its body.
    pub fn account_exists(&self, id: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM account WHERE id=?)",
                [id],
                |r| r.get(0),
            )
            .safe()
    }

    /// Read the provider identifier without deserializing the key.
    pub fn credential_agent(&self, key_id: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT agent FROM credential WHERE id=?", [key_id], |r| {
                r.get(0)
            })
            .optional()
            .safe()
    }

    /// Match both transcript text (or the filename) and optional raw attachment
    /// bytes without returning any credentials to the caller.
    pub fn contains_credential(&self, text: &str, bytes: Option<&[u8]>) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM credential
                 WHERE instr(?,secret)>0 OR instr(?,CAST(secret AS BLOB))>0)",
                params![text, bytes],
                |r| r.get(0),
            )
            .safe()
    }
}
