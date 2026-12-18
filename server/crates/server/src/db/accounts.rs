//! Narrow projections for account metadata. Keys are separate signed rows.
//! Neither listing nor inspection should deserialize a credential.

use super::Db;
use crate::{accounts::Profile, error::Result};
use rusqlite::{OptionalExtension, params};

impl Db {
    pub(crate) fn account_profiles(&self) -> Result<Vec<Profile>> {
        let mut query = self.conn.prepare(
            "SELECT body FROM records
             WHERE kind='account' AND id NOT GLOB 'credential:*' AND body!='null'",
        )?;
        let rows = query.query_map([], |r| r.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }

    pub(crate) fn account_exists(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records
             WHERE kind='account' AND id=? AND body!='null')",
            [id],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn credential_agent(&self, key_id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT json_extract(body,'$.agent') FROM records
                 WHERE kind='account' AND id=? AND body!='null'",
                [key_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Match both transcript text (or the filename) and optional raw attachment
    /// bytes without returning any credentials to the caller.
    pub(crate) fn contains_credential(&self, text: &str, bytes: Option<&[u8]>) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records
             WHERE kind='account' AND id LIKE 'credential:%' AND body!='null'
             AND (instr(?1,json_extract(body,'$.credential'))>0
               OR instr(?2,CAST(json_extract(body,'$.credential') AS BLOB))>0))",
            params![text, bytes],
            |r| r.get(0),
        )?)
    }
}
