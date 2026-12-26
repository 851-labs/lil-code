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
mod changes;
mod checkouts;
mod clients;
mod conversations;
mod delegation;
mod entries;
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

pub use changes::{Observer, Removal, Writes};
pub use checkouts::ThreadBinding;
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
    observer: Option<std::sync::Arc<dyn Observer>>,
    writes: std::cell::RefCell<Writes>,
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
        let tx = self.conn.unchecked_transaction().safe()?;
        self.writes.take();
        Ok(Transaction(tx, self))
    }
}

/// Control a transaction without access to the underlying SQL connection.
/// Dropping the guard rolls back the transaction.
#[must_use = "a dropped transaction rolls back all its writes"]
pub struct Transaction<'db>(rusqlite::Transaction<'db>, &'db Db);

impl Transaction<'_> {
    /// Make all writes durable before notifying observers.
    pub fn commit(self) -> Result<()> {
        let writes = self.1.writes.take();
        self.0.commit().safe()?;
        if let Some(observer) = &self.1.observer {
            observer.committed(self.1, writes);
        }
        Ok(())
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

// Decode nested values while the row is borrowed, without a temporary
// plaintext copy. A nullable column maps to Option<T>.
fn json_column<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<T> {
    use rusqlite::types::Type;
    let value = row.get_ref(index)?;
    let bytes = match value {
        rusqlite::types::ValueRef::Null => b"null".as_slice(),
        _ => value.as_str()?.as_bytes(),
    };
    serde_json::from_slice(bytes)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(index, Type::Text, Box::new(e)))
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

#[cfg(test)]
fn assert_plan(sql: &str, indexes: &[&str]) {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(include_str!("schema.sql")).unwrap();
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let mut rows = stmt.raw_query();
    let mut plan = Vec::new();
    while let Some(row) = rows.next().unwrap() {
        plan.push(row.get::<_, String>(3).unwrap());
    }
    // Iterating a single item's attachments is bounded. No other scan is.
    for step in &plan {
        assert!(
            !step.starts_with("SCAN ")
                || step.contains("VIRTUAL TABLE")
                || step == "SCAN CONSTANT ROW",
            "{sql}: {plan:?}"
        );
        assert!(!step.contains("TEMP B-TREE"), "{sql}: {plan:?}");
    }
    let mut searches = plan
        .iter()
        .filter(|s| s.starts_with("SEARCH "))
        .collect::<Vec<_>>();
    for index in indexes {
        let Some(i) = searches.iter().position(|s| s.contains(index)) else {
            panic!("missing search on {index} for {sql}: {plan:?}");
        };
        searches.swap_remove(i);
    }
}
