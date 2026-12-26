//! Incremental, authenticated state replication. The transport authenticates
//! the immediate peer. Each record also retains its original author's signature
//! so an ordinary peer can forward it unchanged after that author goes offline.
//!
//! A cursor belongs to the sender's local SQL sequence. Imported winners get
//! fresh local sequence numbers for forwarding. Replays and losing writes never
//! advance that sequence. Deleted account and section IDs stay retired.
//! Otherwise the largest (logical stamp, writer ID) wins independently of delivery order.
//!
//! The device layer owns membership and transaction boundaries. This module
//! exports bounded pages. Import authenticates the complete page, validates
//! typed records and plans a merge before mutating the database.

mod merge;
mod retention;
#[cfg(test)]
mod tests;
mod validate;
mod wire;

use crate::kinds::wire as names;
use crate::{Db, Error, Result, SqlResult};
use miso_protocol::{Patch, Thread};
use rusqlite::params;
use std::collections::BTreeSet;

pub use merge::apply;
pub use retention::{freeze, prune};
pub use validate::{InteractionLinks, Validators};
pub use wire::Batch;
use wire::{Record, valid_id};

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_BATCH: usize = 5 * 1024 * 1024;
const MAX_ROWS: usize = 256;
const MAX_ID: usize = 512;

/// Derived from a verified group roster outside the peer packet.
pub struct Authority<'a> {
    /// The public identity that may attest retained history.
    pub founder: &'a str,
    /// Current writers authorized by the signed roster.
    pub active: BTreeSet<String>,
    /// Former writers whose records require a founder proof.
    pub removed: &'a BTreeSet<String>,
}

fn account_deleted(db: &Db, id: &str) -> Result<bool> {
    db.conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind=? AND id=? AND body='null')",
            [names::ACCOUNT, id],
            |r| r.get(0),
        )
        .safe()
}

impl Record {
    fn is_account_profile(&self) -> bool {
        self.kind == names::ACCOUNT && !self.id.starts_with("credential:")
    }

    fn credential_for(&self) -> Option<&str> {
        if self.kind == names::ACCOUNT {
            self.id.strip_prefix("credential:")
        } else {
            None
        }
    }

    /// Both directions omit private patches, including those saved before the
    /// current policy. Never edit an already signed record to redact it.
    fn private_patch(&self, db: &Db, rules: &Validators) -> Result<bool> {
        Ok(self.kind == names::PATCH && !(rules.safe_patch)(db, &self.parse::<Patch>()?)?)
    }

    fn exportable(&self, db: &Db, allowed: &Authority<'_>, rules: &Validators) -> Result<bool> {
        if !self.authorized(allowed) || self.private_patch(db, rules)? {
            return Ok(false);
        }
        if let Some(id) = self.credential_for() {
            return Ok(!account_deleted(db, id)?);
        }
        Ok(true)
    }
}

/// Fetch a bounded prefix of the sender's current rows. A replaced row moves
/// to the end, so overwriting a key between pages cannot lose the new value.
pub fn export_allowed(
    db: &Db,
    after: i64,
    allowed: &Authority<'_>,
    rules: &Validators,
) -> Result<Batch> {
    if after < 0 {
        return Err(Error::invalid("Invalid replication cursor"));
    }
    let mut batch = Batch {
        through: after,
        more: false,
        records: Vec::new(),
    };
    let mut stmt = db
        .conn
        .prepare(
            "SELECT seq,kind,id,stamp,writer,body,sig,proof
             FROM records LEFT JOIN attestations USING(sig)
             WHERE seq>? ORDER BY seq LIMIT ?",
        )
        .safe()?;
    let mut rows = stmt.query(params![after, MAX_ROWS as i64 + 1]).safe()?;
    let mut size = 0;
    for n in 0..=MAX_ROWS {
        let Some(row) = rows.next().safe()? else {
            break;
        };
        if n == MAX_ROWS {
            batch.more = true;
            break;
        }
        let record = Record {
            kind: row.get(1).safe()?,
            id: row.get(2).safe()?,
            stamp: row.get(3).safe()?,
            writer: row.get(4).safe()?,
            body: row.get(5).safe()?,
            sig: row.get(6).safe()?,
            proof: row.get(7).safe()?,
        };
        if record.exportable(db, allowed, rules)? {
            if record.body.len() > MAX_BODY || !valid_id(&record.id) {
                return Err(Error::invalid("Local record exceeds sync limits"));
            }
            size += record.footprint();
            if size > MAX_BATCH {
                batch.more = true;
                break;
            }
            // A client-facing view can contain an absolute path. Only the
            // underlying path-free thread belongs on the peer connection.
            if record.kind == names::THREAD && record.parse::<Thread>()?.path.is_some() {
                return Err(Error::forbidden());
            }
            batch.records.push(record);
        }
        // Advance over excluded rows, never over an eligible row deferred
        // to the next page by the byte budget.
        batch.through = row.get(0).safe()?;
    }
    Ok(batch)
}
