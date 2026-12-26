//! Open and lock a profile before touching the encrypted database.
//! A single device identity is generated on first use.

use crate::{Db, SqlResult};
use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh_base::{PublicKey, SecretKey};
use rusqlite::{Connection, OptionalExtension, config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE};
use std::{
    fs::{self, File, TryLockError},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

// The schema also covers the typed records within the encrypted tables.
const PROFILE_VERSION: i64 = 5;

// A concurrent process launch can retain a duplicate descriptor briefly
// between fork and exec. Explicit unlocking after the connection closes keeps
// a same-process profile restart independent of that unrelated descriptor.
pub(super) struct ProfileLock(File);

impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl Db {
    /// Exclusively lock a profile and open or create its encrypted database.
    /// The lock is held until this handle closes. A failed unlock preserves the identity.
    pub fn open(path: &Path, passphrase: &str) -> anyhow::Result<Self> {
        ensure!(
            passphrase.len() >= 12 && !passphrase.contains('\0'),
            "Use a profile passphrase of at least 12 bytes"
        );
        let (profile, lock) = lock_profile(path)?;
        let conn = unlock(&profile, passphrase)?;
        let key = identity(&conn)?;
        Ok(Self {
            conn,
            key,
            profile,
            observer: None,
            writes: Default::default(),
            _lock: lock,
        })
    }

    /// Return the canonical public identity used in signed records.
    pub fn id(&self) -> String {
        self.public_key().to_string()
    }

    /// Return the verification key for this device.
    pub fn public_key(&self) -> PublicKey {
        self.key.public()
    }

    /// The peer endpoint authenticates as this profile for its entire lifetime.
    pub fn transport_key(&self) -> SecretKey {
        self.key.clone()
    }

    /// Sign a domain-separated message and return unpadded URL-safe base64.
    pub(crate) fn sign(&self, message: &[u8]) -> String {
        B64.encode(self.key.sign(message).to_bytes())
    }
}

fn lock_profile(path: &Path) -> anyhow::Result<(PathBuf, ProfileLock)> {
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(path)?;
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_dir()
            && meta.mode() & 0o077 == 0
            && meta.uid() == rustix::process::geteuid().as_raw(),
        "Choose a private profile directory owned by you (mode 0700)"
    );
    let profile = path.canonicalize()?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(profile.join("server.lock"))?;
    // A concurrent CLI checking vacancy briefly probes this same lock.
    // Give it time to release the descriptor without waiting for a live
    // server. No database is opened before we own the exclusive lock.
    for delay in [2, 4, 8, 16] {
        match lock.try_lock() {
            Ok(()) => return Ok((profile, ProfileLock(lock))),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(delay))
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
    lock.try_lock().context("Profile already in use")?;
    Ok((profile, ProfileLock(lock)))
}

fn unlock(profile: &Path, passphrase: &str) -> anyhow::Result<Connection> {
    let had_wal = profile.join("state.sqlite-wal").try_exists()?;
    let conn = Connection::open_with_flags(
        profile.join("state.sqlite"),
        rusqlite::OpenFlags::default() | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .safe()?;
    let version: String = conn
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .safe()
        .context("SQLCipher is required")?;
    ensure!(!version.is_empty(), "Missing SQLCipher");
    // Bind through SQLCipher's API. The passphrase never appears in SQL text.
    let len = i32::try_from(passphrase.len())?;
    #[expect(unsafe_code, reason = "SQLCipher accepts a key outside the SQL parser")]
    // SAFETY: the connection is exclusively owned here. SQLCipher copies
    // the specified number of bytes before the borrowed passphrase expires.
    let status =
        unsafe { rusqlite::ffi::sqlite3_key(conn.handle(), passphrase.as_ptr().cast(), len) };
    ensure!(
        status == rusqlite::ffi::SQLITE_OK,
        "Profile encryption failed (code {status})"
    );
    // Closing the last SQLite connection normally checkpoints any outstanding
    // WAL. Leave recovery to the profile's own version. For a clean profile,
    // normal close still removes empty sidecars created by the schema check.
    if had_wal {
        conn.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .safe()?;
    }
    let objects: i64 = conn
        .query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))
        .safe()
        .context("Could not unlock profile")?;
    let schema: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .safe()?;
    // Check the format before installing any tables or changing journal mode.
    ensure!(
        schema <= PROFILE_VERSION,
        "This profile needs a newer version of Miso"
    );
    ensure!(
        schema == PROFILE_VERSION || (schema == 0 && objects == 0),
        "This profile uses an earlier data format. Choose a new profile for this build"
    );
    if had_wal {
        conn.set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)
            .safe()?;
    }
    conn.execute_batch(include_str!("schema.sql")).safe()?;
    Ok(conn)
}

fn identity(conn: &Connection) -> anyhow::Result<SecretKey> {
    let seed = conn
        .query_row("SELECT seed FROM identity WHERE slot=1", [], |r| {
            r.get::<_, [u8; 32]>(0).map(Zeroizing::new)
        })
        .optional()
        .safe()?;
    let key = match seed {
        Some(seed) => SecretKey::from_bytes(&seed),
        None => {
            let key = SecretKey::generate();
            let raw = Zeroizing::new(key.to_bytes());
            conn.execute("INSERT INTO identity VALUES(1,?)", [raw.as_slice()])
                .safe()?;
            key
        }
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incompatible_profiles_are_left_intact() {
        for version in [0, 1, 2, 3, 4, PROFILE_VERSION + 1] {
            check_incompatible_profile(version);
        }
    }

    #[test]
    fn incompatible_profile_keeps_uncheckpointed_history_in_its_own_log() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profile");
        let password = "isolated WAL test";
        let db = Db::open(&path, password).unwrap();
        // Model an earlier server exiting before its last checkpoint.
        db.conn
            .set_db_config(SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)
            .unwrap();
        db.conn.pragma_update(None, "user_version", 3).unwrap();
        drop(db);

        let snapshot = || {
            [
                fs::read(path.join("state.sqlite")).unwrap(),
                fs::read(path.join("state.sqlite-wal")).unwrap(),
            ]
        };
        let before = snapshot();
        assert!(!before[1].is_empty());
        let error = Db::open(&path, password).err().unwrap();
        assert_eq!(
            error.to_string(),
            "This profile uses an earlier data format. Choose a new profile for this build"
        );
        assert!(snapshot() == before);
    }

    fn check_incompatible_profile(version: i64) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("profile");
        let password = "future profile fixture";
        let db = Db::open(&path, password).unwrap();
        let current: i64 = db
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(current, PROFILE_VERSION);
        db.conn
            .pragma_update(None, "user_version", version)
            .unwrap();
        drop(db);

        let database = path.join("state.sqlite");
        let before = fs::read(&database).unwrap();
        assert!(!path.join("state.sqlite-wal").exists());
        for _ in 0..2 {
            let error = Db::open(&path, password).err().unwrap();
            let expected = if version > current {
                "newer version"
            } else {
                "earlier data format"
            };
            assert!(error.to_string().contains(expected));
            assert_eq!(fs::read(&database).unwrap(), before);
            assert!(!path.join("state.sqlite-wal").exists());
            assert!(!path.join("state.sqlite-shm").exists());
        }
    }

    #[test]
    fn restart_does_not_wait_for_unrelated_descriptor_copies() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("device");
        let password = "temporary test profile";
        let first = Db::open(&path, password).unwrap();
        let id = first.id();
        let copy = first._lock.0.try_clone().unwrap();
        assert!(Db::open(&path, password).is_err());
        drop(first);
        let second = Db::open(&path, password).unwrap();
        assert_eq!(second.id(), id);
        drop(copy);
        assert!(Db::open(&path, password).is_err());
    }
}
