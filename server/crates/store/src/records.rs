//! Replicated records. Signing, logical time and the local sequence cursor
//! are separate so pruning a departed writer cannot rewind either clock.

use crate::{Db, Error, Result, SqlResult, kinds::Shared};
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

// Preserve exact logical counters even when observed by a JavaScript client.
pub(crate) const MAX_STAMP: i64 = (1 << 53) - 1;

impl Db {
    /// Decode the current signed value, treating a tombstone as missing.
    pub fn read<T: DeserializeOwned>(&self, key: Shared<T>, id: &str) -> Result<T> {
        self.find(key, id)?.ok_or_else(Error::missing)
    }

    /// Read an optional signed value without masking decode or storage failures.
    pub fn find<T: DeserializeOwned>(&self, key: Shared<T>, id: &str) -> Result<Option<T>> {
        self.optional(key.name(), id)
    }

    /// Sign and replace a shared record in the caller's transaction.
    pub fn write<T: Serialize>(&self, key: Shared<T>, id: &str, value: &T) -> Result<()> {
        self.put(key.name(), id, value)
    }

    /// Sign a JSON null for a kind that supports deletion.
    pub fn tombstone<T>(&self, key: Shared<T>, id: &str) -> Result<()> {
        self.put(key.name(), id, &())
    }

    /// Temporary string API for worker, views and steering during the streaming rewrite.
    #[doc(hidden)]
    pub fn get<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<T> {
        self.optional(kind, id)?.ok_or_else(Error::missing)
    }

    /// Temporary string API for views.
    #[doc(hidden)]
    pub fn optional<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let body: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM records WHERE kind=? AND id=? AND body != 'null'",
                [kind, id],
                |r| r.get(0),
            )
            .optional()
            .safe()?;
        body.map(|text| Ok(serde_json::from_str(&Zeroizing::new(text))?))
            .transpose()
    }

    /// List live records of one kind in descending version order.
    pub fn list<T: DeserializeOwned>(&self, key: Shared<T>) -> Result<Vec<T>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT body FROM records
                 WHERE kind=? AND body != 'null'
                 ORDER BY stamp DESC, writer DESC, id",
            )
            .safe()?;
        let rows = stmt
            .query_map([key.name()], |r| r.get::<_, String>(0))
            .safe()?;
        rows.map(|row| Ok(serde_json::from_str(&Zeroizing::new(row.safe()?))?))
            .collect()
    }

    /// Read the local sequence cursor, which survives record pruning.
    pub fn revision(&self) -> Result<i64> {
        self.conn
            .query_row(
                "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='records'),0)",
                [],
                |r| r.get(0),
            )
            .safe()
    }

    // Observe inside the same transaction as the imported page. Never use
    // max(live stamps) as a clock. Revocation can prune the last writer.
    pub(crate) fn observe(&self, stamp: i64) -> Result<()> {
        if !(0..=MAX_STAMP).contains(&stamp) {
            return Err(Error::invalid("Invalid record clock"));
        }
        self.conn
            .execute(
                "UPDATE local_clock SET stamp=? WHERE slot=1 AND stamp<?",
                [stamp, stamp],
            )
            .safe()?;
        Ok(())
    }

    /// Temporary string API for worker, views and steering.
    #[doc(hidden)]
    pub fn put(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        if body.len() > 4 * 1024 * 1024 {
            return Err(Error::invalid("Record exceeds 4 MiB"));
        }
        let stamp: i64 = self
            .conn
            .query_row(
                "UPDATE local_clock SET stamp=stamp+1 WHERE slot=1 AND stamp<? RETURNING stamp",
                [MAX_STAMP],
                |r| r.get(0),
            )
            .optional()
            .safe()?
            .ok_or(Error::conflict(
                "clock_exhausted",
                "Profile clock is exhausted",
            ))?;
        let writer = self.id();
        let message = Zeroizing::new(signing_bytes(kind, id, stamp, &writer, &body)?);
        let sig = self.sign(&message);
        self.conn
            .execute(
                "INSERT OR REPLACE INTO records(kind,id,stamp,writer,body,sig) VALUES(?,?,?,?,?,?)",
                params![kind, id, stamp, writer, body.as_str(), sig],
            )
            .safe()?;
        Ok(())
    }
}

pub(crate) fn signing_bytes(
    kind: &str,
    id: &str,
    stamp: i64,
    writer: &str,
    body: &str,
) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "lil-code/record/1",
        kind,
        id,
        stamp,
        writer,
        body,
    ))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds;

    #[test]
    fn pruning_records_cannot_rewind_the_clock_or_cursor() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("device");
        let password = "temporary test profile";
        let db = Db::open(&path, password).unwrap();
        db.observe(100).unwrap();
        db.write(kinds::PIN, "first", &true).unwrap();
        let seq = db.revision().unwrap();
        db.conn.execute("DELETE FROM records", []).unwrap();
        assert_eq!(db.revision().unwrap(), seq);
        drop(db);
        let db = Db::open(&path, password).unwrap();
        db.write(kinds::PIN, "first", &false).unwrap();
        assert!(db.revision().unwrap() > seq);
        let stamp: i64 = db
            .conn
            .query_row("SELECT stamp FROM records", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stamp, 102);
    }
}
