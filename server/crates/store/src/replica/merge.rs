//! Plan the entire merge against one snapshot before writing any changes.
//! The caller owns the SQLite transaction so the page and its cursor commit
//! together. Ineligible records can still advance the local logical clock.

use super::{
    Authority, Batch, Record, Validators, account_deleted, retention,
    wire::{Ownership, Page},
};
use crate::kinds::wire as names;
use crate::{Db, Error, Result, SqlResult};
use rusqlite::{OptionalExtension, Row, params};
use std::collections::BTreeSet;

/// Authenticate the entire page and apply its winning versions.
/// Call inside the transaction that also advances the sender's cursor.
pub fn apply(db: &Db, batch: Batch, allowed: &Authority<'_>, rules: &Validators) -> Result<usize> {
    let page = batch.authenticate(allowed)?;
    let plan = Merge::plan(db, &batch, &page, rules)?;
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

        // A stale rename must never resurrect a deleted account or section.
        // Credentials, preferences and thread placement remain reversible.
        let permanent = incoming.is_account_profile() || incoming.kind == names::SECTION;
        let removed = permanent && self.tombstone;
        let removing = permanent && incoming.body == "null";
        Ok((removing, candidate) > (removed, current))
    }
}

struct Merge<'a> {
    winners: Vec<&'a Record>,
    new: BTreeSet<(&'a str, &'a str)>,
    retired: BTreeSet<&'a str>,
}

impl<'a> Merge<'a> {
    fn plan(db: &Db, batch: &'a Batch, page: &Page<'_>, rules: &Validators) -> Result<Self> {
        // A key rotation can precede the profile's tombstone on the page.
        let mut retired: BTreeSet<_> = batch
            .records
            .iter()
            .filter(|r| r.is_account_profile() && r.body == "null")
            .map(|r| r.id.as_str())
            .collect();
        let mut current = db
            .conn
            .prepare("SELECT stamp,writer,sig,body='null' FROM record WHERE kind=? AND id=?")
            .safe()?;
        let mut winners = Vec::new();
        let mut new = BTreeSet::new();
        for record in &batch.records {
            record.validate(db, page, rules)?;
            if record.private_patch(db, rules)? {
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
                .optional()
                .safe()?;
            if let Some(version) = stored {
                if record.is_account_profile() && version.tombstone {
                    retired.insert(&record.id);
                }
                if !version.superseded_by(record)? {
                    continue;
                }
            } else if matches!(record.kind.as_str(), names::THREAD | names::TURN) {
                new.insert((record.kind.as_str(), record.id.as_str()));
            }
            winners.push(record);
        }
        super::validate::history(db, &winners)?;
        Ok(Self {
            winners,
            retired,
            new,
        })
    }

    fn install(self, db: &Db, batch: &Batch) -> Result<usize> {
        if let Some(highest) = batch.records.iter().map(|r| r.stamp).max() {
            db.observe(highest)?;
        }
        retention::keep_proofs(db, batch)?;
        let mut insert = db
            .conn
            .prepare(
                "INSERT OR REPLACE INTO record(kind,id,stamp,writer,body,sig) VALUES(?,?,?,?,?,?)",
            )
            .safe()?;
        let mut changed = self.winners.len();
        for r in self.winners {
            insert
                .execute(params![r.kind, r.id, r.stamp, r.writer, r.body, r.sig])
                .safe()?;
            db.received(
                &r.kind,
                &r.id,
                self.new.contains(&(r.kind.as_str(), r.id.as_str())),
            )?;
        }
        for id in self.retired {
            changed += db
                .conn
                .execute(
                    "DELETE FROM record WHERE kind=? AND id=?",
                    params![names::ACCOUNT, format!("credential:{id}")],
                )
                .safe()?;
        }
        Ok(changed)
    }
}
