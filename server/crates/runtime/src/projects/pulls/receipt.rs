//! Publishing a pull request is not repeatable. Leave a null receipt when
//! the client cannot distinguish a lost reply from a failed publication.

use super::uncertain;
use crate::{
    App, Error, Result,
    db::{Db, Lookup, ReceiptKey},
};
use miso_protocol::PublishedPull;
use miso_store::kinds;

// A competing request may have claimed this ID during preflight. Recheck
// under the profile lock and commit the reservation before contacting GitHub.
pub(super) fn reserve(key: &ReceiptKey<'_>, db: &Db) -> Result<Option<PublishedPull>> {
    let conflict = || Error::conflict("request_conflict", "Request ID already reserved");
    if db.read_local(kinds::JOINING, &key.request)?.is_some()
        || db.read_local(kinds::FORWARDED, &key.request)?.is_some()
    {
        return Err(conflict());
    }
    match key.lookup(db)? {
        Lookup::Vacant => {
            key.insert(db, &serde_json::Value::Null)?;
            Ok(None)
        }
        Lookup::Conflict => Err(conflict()),
        Lookup::Replay(None) => Err(uncertain()),
        Lookup::Replay(Some(result)) => Ok(Some(result)),
    }
}

pub(super) fn complete(key: &ReceiptKey<'_>, app: &App, result: &PublishedPull) -> Result<()> {
    let db = app.lock().map_err(|_| uncertain())?;
    key.complete(&db, result).map_err(|_| uncertain())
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
            request: "publish".into(),
            fingerprint: blake3::hash(b"publish"),
        };

        for kind in [kinds::JOINING, kinds::FORWARDED] {
            let request = kind.name().to_owned();
            db.write_local(kind, &request, key.fingerprint.as_bytes())
                .unwrap();
            let competing = ReceiptKey { request, ..key };
            assert!(matches!(reserve(&competing, &db), Err(e) if e.code == "request_conflict"));
        }

        assert!(reserve(&key, &db).unwrap().is_none());
        assert!(matches!(reserve(&key, &db), Err(e) if e.code == "publication_unknown"));
        let changed = ReceiptKey {
            fingerprint: blake3::hash(b"changed"),
            ..key
        };
        assert!(matches!(reserve(&changed, &db), Err(e) if e.code == "request_conflict"));
    }
}
