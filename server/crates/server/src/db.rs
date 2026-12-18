//! Per-user SQLCipher store. Local changes and their receipts share a
//! transaction. Only signed records participate in replication.

mod accounts;
mod checkouts;
mod history;
mod local;
mod profile;
mod receipts;
mod records;
pub(crate) mod replica;
mod tasks;

pub(crate) use receipts::{Lookup, ReceiptKey};
pub(crate) use records::{MAX_STAMP, signing_bytes};

use crate::error::Result;
use iroh::SecretKey;
use profile::ProfileLock;
use rusqlite::Connection;
use std::path::PathBuf;

pub(crate) struct Db {
    conn: Connection,
    pub(crate) profile: PathBuf,
    key: SecretKey,
    // Drop after SQLite closes so another server cannot unlock mid-shutdown.
    _lock: ProfileLock,
}

impl Db {
    #[cfg(test)]
    pub(crate) fn execute_test_sql(&self, sql: &str) -> Result<()> {
        self.conn.execute_batch(sql)?;
        Ok(())
    }

    /// The profile mutex keeps this connection exclusive. Begin through a
    /// shared reference so handlers can use the same Db methods inside a
    /// transaction. SQLite rejects nesting. Dropping the guard rolls back.
    pub(crate) fn transaction(&self) -> Result<Transaction<'_>> {
        Ok(Transaction(self.conn.unchecked_transaction()?))
    }
}

/// Only expose transaction control. The SQLite guard itself dereferences to
/// the raw connection, which should stay private to the store.
#[must_use = "a dropped transaction rolls back all its writes"]
pub(crate) struct Transaction<'db>(rusqlite::Transaction<'db>);

impl Transaction<'_> {
    pub(crate) fn commit(self) -> Result<()> {
        Ok(self.0.commit()?)
    }

    pub(crate) fn rollback(self) -> Result<()> {
        Ok(self.0.rollback()?)
    }
}
