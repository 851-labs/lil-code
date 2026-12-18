//! Revocation freezes specific accepted versions. A founder signature binds
//! the original author to one exact record signature, independent of clocks.
//! Proofs travel on records, keeping the roster independent of history size.

use super::Batch;
use crate::{db::Db, error::Result};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};

pub(super) fn message(writer: &str, sig: &str) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "lil-code/retained-record/1",
        writer,
        sig,
    ))?)
}

/// An existing copy may have arrived before revocation. Preserve the
/// verified proof even when the matching row is already installed.
pub(super) fn keep_proofs(db: &Db, batch: &Batch) -> Result<()> {
    let mut insert = db
        .conn
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")?;
    for record in &batch.records {
        if let Some(proof) = &record.proof {
            insert.execute([&record.sig, proof])?;
        }
    }
    Ok(())
}

/// The founder calls this in the transaction that removes the writer.
pub fn freeze(db: &Db, writer: &str) -> Result<()> {
    let mut stmt = db.conn.prepare("SELECT sig FROM records WHERE writer=?")?;
    let mut insert = db
        .conn
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")?;
    let signatures = stmt.query_map([writer], |r| r.get::<_, String>(0))?;
    for sig in signatures {
        let sig = sig?;
        let proof = B64.encode(db.key.sign(&message(writer, &sig)?).to_bytes());
        insert.execute([sig, proof])?;
    }
    Ok(())
}

/// A partitioned replica may have accepted newer writes before learning of
/// revocation. A fresh scan restores the founder's attested versions.
pub fn prune(db: &Db, revoked: &str) -> Result<usize> {
    Ok(db.conn.execute(
        "DELETE FROM records WHERE writer=? AND NOT EXISTS
        (SELECT 1 FROM attestations WHERE attestations.sig=records.sig)",
        [revoked],
    )?)
}
