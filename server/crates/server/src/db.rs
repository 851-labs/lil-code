//! Per-user SQLCipher store. Local changes and their receipts share a
//! transaction. Only signed records participate in replication.

mod accounts;
mod checkouts;
mod history;
mod local;
mod profile;
mod receipts;
mod records;

pub(crate) use receipts::{Lookup, ReceiptKey};
pub(crate) use records::{MAX_STAMP, signing_bytes};

use crate::error::Result;
use iroh::SecretKey;
use profile::ProfileLock;
use rusqlite::{Connection, Transaction};
use std::path::PathBuf;

pub(crate) struct Db {
    pub(crate) conn: Connection,
    pub(crate) profile: PathBuf,
    key: SecretKey,
    // Drop after SQLite closes so another server cannot unlock mid-shutdown.
    _lock: ProfileLock,
}

impl Db {
    /// The profile mutex keeps this connection exclusive. Begin through a
    /// shared reference so handlers can use the same Db methods inside a
    /// transaction. SQLite rejects nesting. Dropping the guard rolls back.
    pub(crate) fn transaction(&self) -> Result<Transaction<'_>> {
        Ok(self.conn.unchecked_transaction()?)
    }
}
