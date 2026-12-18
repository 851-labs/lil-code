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
mod sessions;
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

// Abort real SQLite writes on one connection. Leave the surrounding
// transaction and the caller's normal error handling intact.
#[cfg(test)]
impl Db {
    pub(crate) fn fail_receipt_writes(&self, fail: bool) {
        let sql = if fail {
            "CREATE TEMP TRIGGER fail_receipt BEFORE INSERT ON receipts
             BEGIN SELECT RAISE(ABORT, 'simulated receipt failure'); END;"
        } else {
            "DROP TRIGGER fail_receipt"
        };
        self.conn.execute_batch(sql).unwrap();
    }

    pub(crate) fn fail_receipt_completion(&self) {
        self.conn
            .execute_batch(
                "CREATE TEMP TRIGGER fail_completion BEFORE UPDATE ON receipts
             BEGIN SELECT RAISE(ABORT, 'simulated receipt completion failure'); END;",
            )
            .unwrap();
    }

    pub(crate) fn fail_task_run_writes(&self, fail: bool) {
        let sql = if fail {
            "CREATE TEMP TRIGGER fail_run BEFORE INSERT ON private
             WHEN new.kind LIKE 'taskRun:%'
             BEGIN SELECT RAISE(ABORT, 'simulated task history failure'); END;"
        } else {
            "DROP TRIGGER fail_run"
        };
        self.conn.execute_batch(sql).unwrap();
    }
}
