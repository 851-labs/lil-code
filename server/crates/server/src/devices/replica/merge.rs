//! Plan the entire merge against one snapshot before writing any changes.
//! The caller owns the SQLite transaction so the page and its cursor commit
//! together. Ineligible records can still advance the local logical clock.

use super::{
    Authority, Batch, Record, account_deleted, retention,
    wire::{Ownership, Writers},
};
use crate::{
    db::Db,
    error::{Error, Result},
};
use rusqlite::{OptionalExtension, Row, params};
use std::collections::BTreeSet;

pub(crate) fn apply(db: &Db, batch: Batch, allowed: &Authority<'_>) -> Result<usize> {
    let writers = batch.authenticate(allowed)?;
    let plan = Merge::plan(db, &batch, &writers)?;
    plan.install(db, &batch)
}

/// A stored version needs only its comparison fields. Never fetch the existing
/// payload merely to resolve a conflict over an account credential.
struct StoredVersion {
    stamp: i64,
    writer: String,
    signature: String,
    tombstone: bool,
}

impl StoredVersion {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            stamp: row.get(0)?,
            writer: row.get(1)?,
            signature: row.get(2)?,
            tombstone: row.get(3)?,
        })
    }

    fn superseded_by(&self, incoming: &Record) -> Result<bool> {
        if incoming.ownership() == Ownership::OriginalWriter && self.writer != incoming.writer {
            return Err(Error::forbidden());
        }
        let current = (self.stamp, &self.writer);
        let candidate = (incoming.stamp, &incoming.writer);
        if current == candidate && self.signature != incoming.sig {
            return Err(Error::conflict(
                "record_fork",
                "Author signed conflicting records",
            ));
        }

        // Only account profile deletion is permanent. Every other key uses
        // (logical stamp, writer) including credentials and preference resets.
        let removed = incoming.is_account_profile() && self.tombstone;
        let removing = incoming.is_account_profile() && incoming.body == "null";
        Ok((removing, candidate) > (removed, current))
    }
}

struct Merge<'a> {
    winners: Vec<&'a Record>,
    retired: BTreeSet<&'a str>,
}

impl<'a> Merge<'a> {
    fn plan(db: &Db, batch: &'a Batch, writers: &Writers<'_>) -> Result<Self> {
        // A key rotation can precede the profile's tombstone on the page.
        let mut retired: BTreeSet<_> = batch
            .records
            .iter()
            .filter(|r| r.is_account_profile() && r.body == "null")
            .map(|r| r.id.as_str())
            .collect();
        let mut current = db
            .conn
            .prepare("SELECT stamp,writer,sig,body='null' FROM records WHERE kind=? AND id=?")?;
        let mut winners = Vec::new();
        for record in &batch.records {
            record.validate(db, writers)?;
            if record.private_patch(db)? {
                continue;
            }
            if let Some(id) = record.credential_for()
                && (retired.contains(id) || account_deleted(db, id)?)
            {
                retired.insert(id);
                continue;
            }
            let stored = current
                .query_row([&record.kind, &record.id], StoredVersion::from_row)
                .optional()?;
            if let Some(version) = stored {
                if record.is_account_profile() && version.tombstone {
                    retired.insert(&record.id);
                }
                if !version.superseded_by(record)? {
                    continue;
                }
            }
            winners.push(record);
        }
        Ok(Self { winners, retired })
    }

    fn install(self, db: &Db, batch: &Batch) -> Result<usize> {
        if let Some(highest) = batch.records.iter().map(|r| r.stamp).max() {
            db.observe(highest)?;
        }
        retention::keep_proofs(db, batch)?;
        let mut insert = db.conn.prepare(
            "INSERT OR REPLACE INTO records(kind,id,stamp,writer,body,sig) VALUES(?,?,?,?,?,?)",
        )?;
        let mut changed = self.winners.len();
        for r in self.winners {
            insert.execute(params![r.kind, r.id, r.stamp, r.writer, r.body, r.sig])?;
        }
        for id in self.retired {
            changed += db.conn.execute(
                "DELETE FROM records WHERE kind='account' AND id=?",
                [format!("credential:{id}")],
            )?;
        }
        Ok(changed)
    }
}
