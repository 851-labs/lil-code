//! Private rows stay on this machine. There is no writer, signature or
//! replication cursor for these values.

use crate::{
    Db, Result, SqlResult,
    kinds::{self, Local},
};
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

impl Db {
    /// Decode one device-private value, if any.
    pub fn read_local<T: DeserializeOwned>(&self, key: Local<T>, id: &str) -> Result<Option<T>> {
        self.local(key.name(), id)
    }

    /// Insert or replace a device-private value.
    pub fn write_local<T: Serialize>(&self, key: Local<T>, id: &str, value: &T) -> Result<()> {
        self.remember(key.name(), id, value)
    }

    /// Remove one device-private value, if present.
    pub fn remove_local<T>(&self, key: Local<T>, id: &str) -> Result<()> {
        self.forget(key.name(), id)
    }

    /// Temporary string API for worker, views and steering during the streaming rewrite.
    #[doc(hidden)]
    pub fn local<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM private WHERE kind=? AND id=?",
                [kind, id],
                |r| r.get(0),
            )
            .optional()
            .safe()?;
        Ok(value
            .map(|s| serde_json::from_str(&Zeroizing::new(s)))
            .transpose()?)
    }

    /// Temporary string API for worker and steering.
    #[doc(hidden)]
    pub fn remember(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn
            .execute(
                "INSERT OR REPLACE INTO private VALUES(?,?,?)",
                params![kind, id, body.as_str()],
            )
            .safe()?;
        Ok(())
    }

    /// The private table's primary key must reject reused slots, events and
    /// run numbers. Use write_local only when overwriting is intentional.
    pub fn insert_once<T: Serialize>(&self, key: Local<T>, id: &str, value: &T) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn
            .execute(
                "INSERT INTO private VALUES(?,?,?)",
                params![key.name(), id, body.as_str()],
            )
            .safe()?;
        Ok(())
    }

    /// Discard all peer cursors and timestamps after a membership change.
    pub fn reset_sync_cursors(&self) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind IN (?,?)",
                [kinds::CURSOR.name(), kinds::SYNC_TIME.name()],
            )
            .safe()?;
        Ok(())
    }

    /// Invalidate every outstanding local invitation.
    pub fn clear_invites(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM private WHERE kind=?", [kinds::private::INVITE])
            .safe()?;
        Ok(())
    }

    /// Temporary string API for worker approval cleanup.
    #[doc(hidden)]
    pub fn forget(&self, kind: &str, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM private WHERE kind=? AND id=?", [kind, id])
            .safe()?;
        Ok(())
    }

    /// Approval and question decisions belong to one live turn. Cancel and
    /// completion discard both the pending request and any unconsumed answer.
    pub fn clear_prompts(&self, turn_id: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private
                 WHERE kind IN ('approval','decision','question','answer') AND id=?",
                [turn_id],
            )
            .safe()?;
        Ok(())
    }

    /// No local worker survives an interrupted process.
    pub fn clear_all_prompts(&self) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind IN ('approval','decision','question','answer')",
                [],
            )
            .safe()?;
        Ok(())
    }
}
