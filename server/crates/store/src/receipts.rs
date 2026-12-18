//! Idempotency keys are local to one authenticated client. Ordinary mutations
//! store their result in the same transaction as the change. A non-repeatable
//! external operation can reserve the key first and fill in its result later.

use crate::{Db, Error, Result, SqlResult};
use rusqlite::{OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use zeroize::Zeroizing;

/// A client-scoped idempotency key bound to the exact request.
pub struct ReceiptKey<'a> {
    /// Authenticated client, independent of the request body.
    pub client: &'a str,
    /// Caller-provided operation identifier.
    pub request: String,
    /// Digest of the operation and its arguments.
    pub fingerprint: blake3::Hash,
}

/// Possible outcomes of a receipt lookup.
pub enum Lookup<T> {
    /// No reservation or response exists for this client and request.
    Vacant,
    /// The same key was already used for a different operation.
    Conflict,
    /// A matching response, or JSON null for a pending reservation.
    Replay(T),
}

impl Db {
    /// Check for a prior operation without loading its result.
    pub fn has_receipt(&self, client: &str, request: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM receipts WHERE client=? AND request=?)",
                [client, request],
                |row| row.get(0),
            )
            .safe()
    }
}

impl ReceiptKey<'_> {
    /// Compare fingerprints before deserializing the stored response.
    pub fn lookup<T: DeserializeOwned>(&self, db: &Db) -> Result<Lookup<T>> {
        let saved = db
            .conn
            .query_row(
                "SELECT fingerprint, result FROM receipts WHERE client=? AND request=?",
                params![self.client, self.request],
                |row| {
                    Ok((
                        row.get::<_, Vec<u8>>(0)?,
                        Zeroizing::new(row.get::<_, String>(1)?),
                    ))
                },
            )
            .optional()
            .safe()?;
        let Some((fingerprint, result)) = saved else {
            return Ok(Lookup::Vacant);
        };
        if fingerprint != self.fingerprint.as_bytes() {
            return Ok(Lookup::Conflict);
        }
        Ok(Lookup::Replay(serde_json::from_str(&result)?))
    }

    /// Store a new response or reserve a pending operation with JSON null.
    pub fn insert(&self, db: &Db, output: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(output)?);
        db.conn
            .execute(
                "INSERT INTO receipts(client, request, fingerprint, result) VALUES(?,?,?,?)",
                params![
                    self.client,
                    self.request,
                    self.fingerprint.as_bytes(),
                    body.as_str()
                ],
            )
            .safe()?;
        Ok(())
    }

    /// Release only our own reservation after a known non-effect. A stored
    /// result or another input with the same request ID must survive.
    pub fn release_pending(&self, db: &Db) -> Result<()> {
        let changed = db.conn.execute(
            "DELETE FROM receipts WHERE client=? AND request=? AND fingerprint=? AND result='null'",
            params![self.client, self.request, self.fingerprint.as_bytes()],
        ).safe()?;
        if changed != 1 {
            return Err(Error::internal());
        }
        Ok(())
    }

    /// Complete exactly one pending external operation. Never overwrite a
    /// known result, including when a competing request won the race.
    pub fn complete(&self, db: &Db, result: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(result)?);
        let changed = db
            .conn
            .execute(
                "UPDATE receipts SET result=? WHERE client=? AND request=? AND fingerprint=?
                 AND result='null'",
                params![
                    body.as_str(),
                    self.client,
                    self.request,
                    self.fingerprint.as_bytes()
                ],
            )
            .safe()?;
        if changed != 1 {
            return Err(Error::internal());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn a_receipt_rolls_back_with_its_change_and_is_private_to_its_client() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("store"), "test receipt profile").unwrap();
        let key = ReceiptKey {
            client: "first",
            request: "operation".into(),
            fingerprint: blake3::hash(b"input"),
        };
        let result = json!({"created": true});
        {
            let _tx = db.transaction().unwrap();
            db.put("pin", "project", &true).unwrap();
            key.insert(&db, &result).unwrap();
        }
        assert!(db.list::<bool>("pin").unwrap().is_empty());
        assert!(matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Vacant));
        key.insert(&db, &Value::Null).unwrap();
        let other = ReceiptKey {
            client: key.client,
            request: key.request.clone(),
            fingerprint: blake3::hash(b"different"),
        };
        assert!(other.release_pending(&db).is_err());
        key.release_pending(&db).unwrap();
        key.insert(&db, &result).unwrap();
        assert!(key.release_pending(&db).is_err());
        assert!(!db.has_receipt("second", "operation").unwrap());
        assert!(key.complete(&db, &json!({})).is_err());
        assert!(
            matches!(key.lookup::<Value>(&db).unwrap(), Lookup::Replay(saved) if saved == result)
        );
    }
}
