//! SQLCipher holds both the replicated records and strictly local state.
//! Only records may leave this profile. Local changes and receipts commit together.
use crate::error::{Error, Result};
use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use iroh::SecretKey;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

// Preserve exact logical counters even when observed by a JavaScript client.
pub(crate) const MAX_STAMP: i64 = (1 << 53) - 1;

// A concurrent process launch can retain a duplicate descriptor briefly
// between fork and exec. Explicit unlocking after the connection closes keeps
// a same-process profile restart independent of that unrelated descriptor.
struct ProfileLock(File);
impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub struct Db {
    pub conn: Connection,
    pub key: SecretKey,
    pub profile: PathBuf,
    _lock: ProfileLock,
}

impl Db {
    pub fn open(path: &Path, passphrase: &str) -> anyhow::Result<Self> {
        ensure!(
            passphrase.len() >= 12 && !passphrase.contains('\0'),
            "Use a profile passphrase of at least 12 bytes"
        );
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
        lock.try_lock().context("Profile already in use")?;
        let conn = Connection::open_with_flags(
            profile.join("state.sqlite"),
            rusqlite::OpenFlags::default() | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        let version: String = conn
            .query_row("PRAGMA cipher_version", [], |r| r.get(0))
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
            "Profile encryption failed"
        );
        conn.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
            .context("Could not unlock profile")?;
        let schema: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            schema <= 1,
            "This profile needs a newer version of Lil Code"
        );
        conn.execute_batch(include_str!("schema.sql"))?;
        let seed = conn
            .query_row("SELECT seed FROM identity WHERE slot=1", [], |r| {
                r.get::<_, [u8; 32]>(0)
            })
            .optional()?;
        let key = match seed {
            Some(seed) => SecretKey::from_bytes(&Zeroizing::new(seed)),
            None => {
                let key = SecretKey::generate();
                let raw = Zeroizing::new(key.to_bytes());
                conn.execute("INSERT INTO identity VALUES(1,?)", [raw.as_slice()])?;
                key
            }
        };
        Ok(Self {
            conn,
            key,
            profile,
            _lock: ProfileLock(lock),
        })
    }
    pub fn id(&self) -> String {
        self.key.public().to_string()
    }

    pub fn local<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let value: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM private WHERE kind=? AND id=?",
                [kind, id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value.map(|s| serde_json::from_str(&s)).transpose()?)
    }
    pub fn remember(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO private VALUES(?,?,?)",
            params![kind, id, serde_json::to_string(value)?],
        )?;
        Ok(())
    }
    pub fn get<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<T> {
        let body: String = self
            .conn
            .query_row(
                "SELECT body FROM records WHERE kind=? AND id=? AND body != 'null'",
                [kind, id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(Error::missing)?;
        Ok(serde_json::from_str(&Zeroizing::new(body))?)
    }
    pub fn list<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        let mut stmt=self.conn.prepare("SELECT body FROM records WHERE kind=? AND body != 'null' ORDER BY stamp DESC, writer DESC,id")?;
        let rows = stmt.query_map([kind], |r| r.get::<_, String>(0))?;
        rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
    }
    pub fn revision(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT coalesce((SELECT seq FROM sqlite_sequence WHERE name='records'),0)",
            [],
            |r| r.get(0),
        )?)
    }
    // Observe inside the same transaction as the imported page. Never use
    // max(live stamps) as a clock. Revocation can prune the last writer.
    pub fn observe(&self, stamp: i64) -> Result<()> {
        if !(0..=MAX_STAMP).contains(&stamp) {
            return Err(Error::invalid("Invalid record clock"));
        }
        self.conn.execute(
            "UPDATE local_clock SET stamp=? WHERE slot=1 AND stamp<?",
            [stamp, stamp],
        )?;
        Ok(())
    }
    pub fn put(&self, kind: &str, id: &str, value: &impl Serialize) -> Result<()> {
        let body = Zeroizing::new(serde_json::to_string(value)?);
        if body.len() > 4 * 1024 * 1024 {
            return Err(Error::invalid("Record exceeds 4 MiB"));
        }
        let stamp: i64 = self
            .conn
            .query_row(
                "UPDATE local_clock SET stamp=stamp+1 WHERE slot=1 AND stamp<? RETURNING stamp",
                [MAX_STAMP],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::conflict(
                "clock_exhausted",
                "Profile clock is exhausted",
            ))?;
        let writer = self.id();
        let message = Zeroizing::new(signing_bytes(kind, id, stamp, &writer, &body)?);
        let sig = B64.encode(self.key.sign(&message).to_bytes());
        self.conn.execute(
            "INSERT OR REPLACE INTO records(kind,id,stamp,writer,body,sig) VALUES(?,?,?,?,?,?)",
            params![kind, id, stamp, writer, body.as_str(), sig],
        )?;
        Ok(())
    }
}
pub fn signing_bytes(
    kind: &str,
    id: &str,
    stamp: i64,
    writer: &str,
    body: &str,
) -> Result<Vec<u8>> {
    Ok(serde_json::to_vec(&(
        "lil-code/record/1",
        kind,
        id,
        stamp,
        writer,
        body,
    ))?)
}

use lil_code_protocol::{Item, Thread, Turn};
type History = (Vec<Turn>, Vec<Item>, Option<u64>);

impl Db {
    /// Newest complete turns first in SQL, oldest first on the wire. Always
    /// include one turn even if that single turn consumes the whole budget.
    pub fn page(&self, t: &Thread, before: Option<u64>, limit: usize) -> Result<History> {
        let before = before.unwrap_or(u64::MAX).min(i64::MAX as u64) as i64;
        let mut query=self.conn.prepare(
            "SELECT body FROM records WHERE kind='turn' AND writer=? AND json_extract(body,'$.threadId')=?
                AND json_extract(body,'$.number')<? ORDER BY json_extract(body,'$.number') DESC LIMIT ?"
        )?;
        let mut items=self.conn.prepare(
            "SELECT body FROM records WHERE kind='item' AND writer=? AND json_extract(body,'$.threadId')=?
                AND json_extract(body,'$.turnId')=? ORDER BY json_extract(body,'$.position') DESC"
        )?;
        let mut rows = query.query(params![t.owner_id, t.thread_id, before, limit as i64 + 1])?;
        let mut page = Vec::<Turn>::new();
        let mut history = Vec::<Item>::new();
        let mut bytes = 0usize;
        let mut next = None;
        'page: while let Some(row) = rows.next()? {
            let more = || page.last().map(|turn| turn.number);
            if page.len() == limit {
                next = more();
                break;
            }
            let body: String = row.get(0)?;
            let turn: Turn = serde_json::from_str(&body)?;
            bytes += body.len();
            let mut values = items.query(params![t.owner_id, t.thread_id, turn.turn_id])?;
            let mut slice = Vec::new();
            while let Some(value) = values.next()? {
                let body: String = value.get(0)?;
                bytes += body.len();
                if bytes > 8 * 1024 * 1024 && !page.is_empty() {
                    next = more();
                    break 'page;
                }
                if bytes > 20 * 1024 * 1024 {
                    return Err(Error::invalid("Turn exceeds snapshot limit"));
                }
                slice.push(serde_json::from_str::<Item>(&body)?);
            }
            page.push(turn);
            history.append(&mut slice);
        }
        page.reverse();
        history.reverse();
        Ok((page, history, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn pruning_records_cannot_rewind_the_clock_or_cursor() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("device");
        let password = "temporary test profile";
        let db = Db::open(&path, password).unwrap();
        db.observe(100).unwrap();
        db.put("pin", "first", &true).unwrap();
        let seq = db.revision().unwrap();
        db.conn.execute("DELETE FROM records", []).unwrap();
        assert_eq!(db.revision().unwrap(), seq);
        drop(db);
        let db = Db::open(&path, password).unwrap();
        db.put("pin", "first", &false).unwrap();
        assert!(db.revision().unwrap() > seq);
        let stamp: i64 = db
            .conn
            .query_row("SELECT stamp FROM records", [], |r| r.get(0))
            .unwrap();
        assert_eq!(stamp, 102);
    }
}
