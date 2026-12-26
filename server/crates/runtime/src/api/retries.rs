//! Fingerprint the complete JSON parameters before typed decoding. A retry
//! must keep omitted fields omitted, even when a typed decoder has defaults.

use super::route::Handler;
use crate::{
    db::{Db, Lookup, ReceiptKey},
    error::{Error, Result},
};
use miso_store::kinds;
use serde_json::Value;
use zeroize::Zeroizing;

pub(super) fn identify<'a>(client: &'a str, name: &str, params: &Value) -> Result<ReceiptKey<'a>> {
    let request = params
        .get("requestId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= 128)
        .ok_or(Error::invalid("Provide requestId of 1 to 128 bytes"))?
        .to_owned();
    let input = Zeroizing::new(serde_json::to_vec(&(name, params))?);
    Ok(ReceiptKey {
        client,
        request,
        fingerprint: blake3::hash(&input),
    })
}

pub(super) fn replay(db: &Db, key: &ReceiptKey<'_>, handler: &Handler) -> Result<Option<Value>> {
    match key.lookup(db)? {
        Lookup::Replay(Value::Null) => {
            return Err(match handler {
                Handler::ExternalWrite { uncertain, .. } => uncertain(),
                _ => Error::internal(),
            });
        }
        Lookup::Replay(output) => return Ok(Some(output)),
        Lookup::Conflict => {
            return Err(Error::conflict(
                "request_conflict",
                "This requestId already has different parameters",
            ));
        }
        Lookup::Vacant => {}
    }

    // A join or forwarded command releases the database lock to contact a peer.
    // These reservations belong only to the local profile owner.
    if key.client == "owner" {
        for kind in [kinds::JOINING, kinds::FORWARDED] {
            let reserved: Option<[u8; 32]> = db.read_local(kind, &key.request)?;
            if reserved.is_some_and(|digest| digest != *key.fingerprint.as_bytes()) {
                return Err(Error::conflict(
                    "request_conflict",
                    "This requestId is reserved for another command",
                ));
            }
        }
    }
    Ok(None)
}
