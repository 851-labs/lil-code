//! Per-user SQLCipher store. Local changes and their receipts share a
//! transaction. Only signed records participate in replication.

mod history;
mod local;
mod profile;
mod receipts;
mod records;

pub(crate) use receipts::{Lookup, ReceiptKey};
pub(crate) use records::{MAX_STAMP, signing_bytes};

use iroh::SecretKey;
use profile::ProfileLock;
use rusqlite::Connection;
use std::path::PathBuf;

pub(crate) struct Db {
    pub conn: Connection,
    pub profile: PathBuf,
    key: SecretKey,
    // Drop after SQLite closes so another server cannot unlock mid-shutdown.
    _lock: ProfileLock,
}
