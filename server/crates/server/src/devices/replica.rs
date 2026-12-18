//! Incremental, authenticated state replication. The transport authenticates
//! the immediate peer. Each record also retains its original author's signature
//! so an ordinary peer can forward it unchanged after that author goes offline.
//!
//! A cursor belongs to the sender's local SQL sequence. Imported winners get
//! fresh local sequence numbers for forwarding. Replays and losing writes never
//! advance that sequence. Permanent account tombstones outrank live profiles.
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

use crate::{
    db::Db,
    error::{Error, Result},
};
use lil_code_protocol::{Patch, Thread};
use rusqlite::params;
use std::collections::BTreeSet;

pub(crate) use merge::apply;
pub(crate) use retention::{freeze, prune};
pub(crate) use wire::Batch;
use wire::{Record, valid_id};

const MAX_BODY: usize = 4 * 1024 * 1024;
const MAX_BATCH: usize = 5 * 1024 * 1024;
const MAX_ROWS: usize = 256;
const MAX_ID: usize = 512;

/// Derived from a verified group roster outside the peer packet.
pub(crate) struct Authority<'a> {
    pub founder: &'a str,
    pub active: BTreeSet<String>,
    pub removed: &'a BTreeSet<String>,
}

fn account_deleted(db: &Db, id: &str) -> Result<bool> {
    Ok(db.conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id=? AND body='null')",
        [id],
        |r| r.get(0),
    )?)
}

impl Record {
    fn is_account_profile(&self) -> bool {
        self.kind == "account" && !self.id.starts_with("credential:")
    }

    fn credential_for(&self) -> Option<&str> {
        if self.kind == "account" {
            self.id.strip_prefix("credential:")
        } else {
            None
        }
    }

    /// Both directions omit private patches, including those saved before the
    /// current policy. Never edit an already signed record to redact it.
    fn private_patch(&self, db: &Db) -> Result<bool> {
        Ok(self.kind == "patch"
            && !crate::projects::protection::safe_patch(db, &self.parse::<Patch>()?)?)
    }

    fn exportable(&self, db: &Db, allowed: &Authority<'_>) -> Result<bool> {
        if !self.authorized(allowed) || self.private_patch(db)? {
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
pub(crate) fn export_allowed(db: &Db, after: i64, allowed: &Authority<'_>) -> Result<Batch> {
    if after < 0 {
        return Err(Error::invalid("Invalid replication cursor"));
    }
    let mut batch = Batch {
        through: after,
        more: false,
        records: Vec::new(),
    };
    let mut stmt = db.conn.prepare(
        "SELECT seq,kind,id,stamp,writer,body,sig,proof
         FROM records LEFT JOIN attestations USING(sig)
         WHERE seq>? ORDER BY seq LIMIT ?",
    )?;
    let mut rows = stmt.query(params![after, MAX_ROWS as i64 + 1])?;
    let mut size = 0;
    for n in 0..=MAX_ROWS {
        let Some(row) = rows.next()? else { break };
        if n == MAX_ROWS {
            batch.more = true;
            break;
        }
        let record = Record {
            kind: row.get(1)?,
            id: row.get(2)?,
            stamp: row.get(3)?,
            writer: row.get(4)?,
            body: row.get(5)?,
            sig: row.get(6)?,
            proof: row.get(7)?,
        };
        if record.exportable(db, allowed)? {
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
            if record.kind == "thread" && record.parse::<Thread>()?.path.is_some() {
                return Err(Error::forbidden());
            }
            batch.records.push(record);
        }
        // Advance over excluded rows, never over an eligible row deferred
        // to the next page by the byte budget.
        batch.through = row.get(0)?;
    }
    Ok(batch)
}
