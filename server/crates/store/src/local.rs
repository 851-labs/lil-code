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
    pub fn local<T: DeserializeOwned>(&self, key: Local<T>, id: &str) -> Result<Option<T>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM private WHERE kind=? AND id=?",
                [key.name(), id],
                |r| r.get(0),
            )
            .optional()
            .safe()?;
        Ok(value
            .map(|s| serde_json::from_str(&Zeroizing::new(s)))
            .transpose()?)
    }

    /// Insert or replace a device-private value.
    pub fn remember<T: Serialize>(&self, key: Local<T>, id: &str, value: &T) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn
            .execute(
                "INSERT OR REPLACE INTO private VALUES(?,?,?)",
                params![key.name(), id, body.as_str()],
            )
            .safe()?;
        self.prompt_changed(key.name(), id);
        Ok(())
    }

    /// Insert a private value only if this key is vacant.
    pub fn insert_once<T: Serialize>(&self, key: Local<T>, id: &str, value: &T) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn
            .execute(
                "INSERT INTO private VALUES(?,?,?)",
                params![key.name(), id, body.as_str()],
            )
            .safe()?;
        self.prompt_changed(key.name(), id);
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

    /// Remove one device-private value, if present.
    pub fn forget<T>(&self, key: Local<T>, id: &str) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind=? AND id=?",
                [key.name(), id],
            )
            .safe()?;
        self.prompt_changed(key.name(), id);
        Ok(())
    }

    /// Approval and question decisions belong to one live turn. Cancel and
    /// completion discard both the pending request and any unconsumed answer.
    pub fn clear_prompts(&self, turn_id: &str) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare_cached("DELETE FROM private WHERE kind IN (?,?,?,?) AND id=? RETURNING kind")
            .safe()?;
        let mut rows = stmt
            .query([
                kinds::APPROVAL.name(),
                kinds::DECISION.name(),
                kinds::QUESTION.name(),
                kinds::ANSWER.name(),
                turn_id,
            ])
            .safe()?;
        while let Some(row) = rows.next().safe()? {
            self.prompt_changed(&row.get::<_, String>(0).safe()?, turn_id);
        }
        Ok(())
    }

    /// No local worker survives an interrupted process.
    pub fn clear_all_prompts(&self) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM private WHERE kind IN (?,?,?,?)",
                [
                    kinds::APPROVAL.name(),
                    kinds::DECISION.name(),
                    kinds::QUESTION.name(),
                    kinds::ANSWER.name(),
                ],
            )
            .safe()?;
        Ok(())
    }
}
