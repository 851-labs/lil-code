//! Private rows stay on this machine. There is no writer, signature or
//! replication cursor for these values.

use super::Db;
use crate::error::Result;
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

impl Db {
    pub(crate) fn local<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM private WHERE kind=? AND id=?",
                [kind, id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value
            .map(|s| serde_json::from_str(&Zeroizing::new(s)))
            .transpose()?)
    }

    pub(crate) fn remember(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn.execute(
            "INSERT OR REPLACE INTO private VALUES(?,?,?)",
            params![kind, id, body.as_str()],
        )?;
        Ok(())
    }

    /// The private table's primary key must reject reused slots, events and
    /// run numbers. Use remember only when overwriting is intentional.
    pub(crate) fn insert_once(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        self.conn.execute(
            "INSERT INTO private VALUES(?,?,?)",
            params![kind, id, body.as_str()],
        )?;
        Ok(())
    }

    pub(crate) fn reset_sync_cursors(&self) -> Result<()> {
        self.conn.execute(
            "DELETE FROM private WHERE kind IN ('cursor','syncTime')",
            [],
        )?;
        Ok(())
    }

    pub(crate) fn clear_invites(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM private WHERE kind='invite'", [])?;
        Ok(())
    }

    pub(crate) fn forget(&self, kind: &str, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM private WHERE kind=? AND id=?", [kind, id])?;
        Ok(())
    }

    /// Approval and question decisions belong to one live turn. Cancel and
    /// completion discard both the pending request and any unconsumed answer.
    pub(crate) fn clear_prompts(&self, turn_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM private
             WHERE kind IN ('approval','decision','question','answer') AND id=?",
            [turn_id],
        )?;
        Ok(())
    }

    /// No local worker survives an interrupted process.
    pub(crate) fn clear_all_prompts(&self) -> Result<()> {
        self.conn.execute(
            "DELETE FROM private WHERE kind IN ('approval','decision','question','answer')",
            [],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_cleanup_keeps_other_turns_and_never_touches_shared_history() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("profile"), "local state test profile").unwrap();
        let kinds = ["approval", "decision", "question", "answer"];
        for kind in kinds {
            db.remember(kind, "first", &true).unwrap();
            db.remember(kind, "second", &true).unwrap();
        }
        db.remember("queue", "first", &true).unwrap();
        db.put("turn", "first", &true).unwrap();
        let seq = db.revision().unwrap();

        db.clear_prompts("first").unwrap();
        for kind in kinds {
            assert_eq!(db.local::<bool>(kind, "first").unwrap(), None);
            assert_eq!(db.local::<bool>(kind, "second").unwrap(), Some(true));
        }
        db.clear_all_prompts().unwrap();
        for kind in kinds {
            assert_eq!(db.local::<bool>(kind, "second").unwrap(), None);
        }
        assert_eq!(db.local::<bool>("queue", "first").unwrap(), Some(true));
        assert!(db.get::<bool>("turn", "first").unwrap());
        assert_eq!(db.revision().unwrap(), seq);
    }
}
