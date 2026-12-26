//! Revocation freezes specific accepted versions. A founder signature binds
//! the original author to one exact record signature, independent of clocks.
//! Proofs travel on records, keeping the roster independent of history size.

use super::Batch;
use crate::{Db, Result, SqlResult};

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
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")
        .safe()?;
    for record in &batch.records {
        if let Some(proof) = &record.proof {
            insert.execute([&record.sig, proof]).safe()?;
        }
    }
    Ok(())
}

/// The founder calls this in the transaction that removes the writer.
pub fn freeze(db: &Db, writer: &str) -> Result<()> {
    let mut stmt = db
        .conn
        .prepare("SELECT sig FROM record WHERE writer=?")
        .safe()?;
    let mut insert = db
        .conn
        .prepare("INSERT OR IGNORE INTO attestations(sig,proof) VALUES(?,?)")
        .safe()?;
    let signatures = stmt.query_map([writer], |r| r.get::<_, String>(0)).safe()?;
    for sig in signatures {
        let sig = sig.safe()?;
        let proof = db.sign(&message(writer, &sig)?);
        insert.execute([sig, proof]).safe()?;
    }
    Ok(())
}

/// A partitioned replica may have accepted newer writes before learning of
/// revocation. A fresh scan restores the founder's attested versions.
pub fn prune(db: &Db, revoked: &str) -> Result<usize> {
    const FILTER: &str = "WHERE writer=? AND NOT EXISTS
        (SELECT 1 FROM attestations WHERE attestations.sig=record.sig)";
    if db.observer.is_some() {
        let mut query = db
            .conn
            .prepare(&format!("SELECT kind,id FROM record {FILTER}"))
            .safe()?;
        let mut rows = query.query([revoked]).safe()?;
        while let Some(row) = rows.next().safe()? {
            db.pruning(
                &row.get::<_, String>(0).safe()?,
                &row.get::<_, String>(1).safe()?,
            )?;
        }
    }
    db.conn
        .execute(&format!("DELETE FROM record {FILTER}"), [revoked])
        .safe()
}
