//! A synchronous, per-user SQLCipher store. Callers hold one profile lock,
//! commit mutations with their receipts, then publish changes. Private rows
//! never participate in signed record replication.
//!
//! The store owns persistence and signing. Callers supply a verified roster
//! and the application-specific validation rules on every replica exchange.

#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod accounts;
mod checkouts;
mod conversations;
mod history;
pub mod kinds;
mod local;
mod profile;
mod receipts;
mod records;
pub mod replica;
mod sessions;
mod sidebar;
mod tasks;
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod testing;

pub use history::HistoryPage;
pub use receipts::{Lookup, ReceiptKey};

use iroh_base::SecretKey;
use miso_protocol::error::{Error, Result};
use profile::ProfileLock;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

/// One exclusive, unlocked profile with a stable device identity.
/// Serialize access externally and release the guard before awaiting I/O.
pub struct Db {
    conn: Connection,
    profile: PathBuf,
    key: SecretKey,
    // Drop after SQLite closes so another server cannot unlock mid-shutdown.
    _lock: ProfileLock,
}

impl Db {
    /// The canonical directory covered by this profile's lock.
    pub fn profile(&self) -> &Path {
        &self.profile
    }

    /// Begin a transaction on this connection. All operations through this
    /// handle participate until commit or rollback. SQLite rejects nesting.
    pub fn transaction(&self) -> Result<Transaction<'_>> {
        self.conn.unchecked_transaction().map(Transaction).safe()
    }
}

/// Control a transaction without access to the underlying SQL connection.
/// Dropping the guard rolls back the transaction.
#[must_use = "a dropped transaction rolls back all its writes"]
pub struct Transaction<'db>(rusqlite::Transaction<'db>);

impl Transaction<'_> {
    /// Make all writes durable before notifying observers.
    pub fn commit(self) -> Result<()> {
        self.0.commit().safe()
    }

    /// Discard all writes and report rollback failures.
    pub fn rollback(self) -> Result<()> {
        self.0.rollback().safe()
    }
}

// Fetch one extra row to detect a following page. SQLite interprets negative
// limits as unbounded, so never narrow or wrap a caller's requested length.
fn fetch_limit(limit: usize) -> Result<i64> {
    i64::try_from(limit)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(|| Error::invalid("Invalid page limit"))
}

// No SQL text, bindings or SQLite errors may cross the storage boundary.
trait SqlResult<T> {
    fn safe(self) -> Result<T>;
}

impl<T> SqlResult<T> for rusqlite::Result<T> {
    fn safe(self) -> Result<T> {
        self.map_err(|_| Error::internal())
    }
}
