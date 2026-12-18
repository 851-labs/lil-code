//! At most one attempt to publish for a given client and request ID.
use lil_code_protocol::PublishedPull;
use rusqlite::{OptionalExtension, params};

use super::uncertain;
use crate::{App, Error, Result, db::Db};

pub(super) struct ReceiptKey<'a> {
    pub(super) client: &'a str,
    pub(super) request: &'a str,
    pub(super) fingerprint: blake3::Hash,
}

impl ReceiptKey<'_> {
    // A competing request may have claimed this ID during preflight. Check
    // again under the profile lock, then commit a null receipt before dispatch.
    // A crash or an ambiguous GitHub response leaves this marker in place.
    pub(super) fn reserve(&self, db: &Db) -> Result<Option<PublishedPull>> {
        let conflict = || Error::conflict("request_conflict", "Request ID already reserved");
        if db.local::<[u8; 32]>("joining", self.request)?.is_some()
            || db.local::<[u8; 32]>("forwarded", self.request)?.is_some()
        {
            return Err(conflict());
        }
        let old = db
            .conn
            .query_row(
                "SELECT fingerprint,result FROM receipts WHERE client=? AND request=?",
                params![self.client, self.request],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((fingerprint, result)) = old {
            if fingerprint != self.fingerprint.as_bytes() {
                return Err(conflict());
            }
            if result == "null" {
                return Err(uncertain());
            }
            return Ok(Some(serde_json::from_str(&result)?));
        }
        db.conn.execute(
            "INSERT INTO receipts VALUES(?,?,?,'null')",
            params![self.client, self.request, self.fingerprint.as_bytes()],
        )?;
        Ok(None)
    }

    pub(super) fn complete(self, app: &App, result: &PublishedPull) -> Result<()> {
        let json = serde_json::to_string(result).map_err(|_| uncertain())?;
        let changed = app
            .lock()
            .map_err(|_| uncertain())?
            .conn
            .execute(
                "UPDATE receipts SET result=? WHERE client=? AND request=? AND fingerprint=?
                AND result='null'",
                params![json, self.client, self.request, self.fingerprint.as_bytes()],
            )
            .map_err(|_| uncertain())?;
        if changed != 1 {
            return Err(uncertain());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recheck_reservations_that_raced_with_preflight() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("profile"), "temporary test profile").unwrap();
        let key = ReceiptKey {
            client: "owner",
            request: "publish",
            fingerprint: blake3::hash(b"publish"),
        };

        for kind in ["joining", "forwarded"] {
            db.remember(kind, kind, key.fingerprint.as_bytes()).unwrap();
            let competing = ReceiptKey {
                request: kind,
                ..key
            };
            assert!(matches!(competing.reserve(&db), Err(e) if e.code == "request_conflict"));
        }

        assert!(key.reserve(&db).unwrap().is_none());
        assert!(matches!(key.reserve(&db), Err(e) if e.code == "publication_unknown"));
        let changed = ReceiptKey {
            fingerprint: blake3::hash(b"changed"),
            ..key
        };
        assert!(matches!(changed.reserve(&db), Err(e) if e.code == "request_conflict"));
    }
}
