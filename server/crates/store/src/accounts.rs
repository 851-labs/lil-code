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
        let mut query = self
            .conn
            .prepare(
                "SELECT body FROM records
                 WHERE kind=? AND id NOT GLOB 'credential:*' AND body!='null'",
            )
            .safe()?;
        let rows = query
            .query_map([key.name()], |r| r.get::<_, String>(0))
            .safe()?;
        rows.map(|row| Ok(serde_json::from_str(&row.safe()?)?))
            .collect()
    }

    /// Check for a live record without reading its body.
    pub fn account_exists(&self, id: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM records
                 WHERE kind=? AND id=? AND body!='null')",
                [wire::ACCOUNT, id],
                |r| r.get(0),
            )
            .safe()
    }

    /// Read the provider identifier without deserializing the key.
    pub fn credential_agent(&self, key_id: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT json_extract(body,'$.agent') FROM records
                 WHERE kind=? AND id=? AND body!='null'",
                [wire::ACCOUNT, key_id],
                |r| r.get(0),
            )
            .optional()
            .safe()
    }

    /// Match both transcript text (or the filename) and optional raw attachment
    /// bytes without returning any credentials to the caller.
    pub fn contains_credential(&self, text: &str, bytes: Option<&[u8]>) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM records
                 WHERE kind=? AND id LIKE 'credential:%' AND body!='null'
                 AND (instr(?,json_extract(body,'$.credential'))>0
                   OR instr(?,CAST(json_extract(body,'$.credential') AS BLOB))>0))",
                params![wire::ACCOUNT, text, bytes],
                |r| r.get(0),
            )
            .safe()
    }
}
