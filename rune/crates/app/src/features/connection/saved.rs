//! How the person last connected, in a private file. It never holds a token.

use lil_rune_core::Launch;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The entry in the credential store for a supplied token.
pub const TOKEN: &str = "direct-token";
const FILE: &str = "connection.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Way {
    /// This app's own profile on this computer.
    Mac,
    /// A server someone else runs, by address and token.
    Address,
}

/// A token this app issued to another client. The server can't list them, so
/// without this a forgotten client ID could never be revoked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Client {
    pub device_id: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub issued_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Saved {
    pub way: Option<Way>,
    /// Off after the person disconnects or stops the server.
    pub reconnect: bool,

    /// A server program the person picked instead of the included one.
    pub helper: Option<PathBuf>,
    pub launch: Launch,
    /// Join a running server even when its options differ from `launch`.
    pub any_options: bool,
    /// Which set of narrow tokens to use. Bumped by "Renew access".
    pub generation: u32,
    /// The server run this app started, so a later launch may still stop it.
    pub started: Option<String>,

    pub url: String,
    pub device_id: Option<String>,
    /// Whether the credential store holds a token for `url`.
    pub token_kept: bool,

    pub clients: Vec<Client>,
}

/// `Ok(None)` when nothing was ever saved.
pub fn read(data: &Path) -> io::Result<Option<Saved>> {
    match fs::read(data.join(FILE)) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The app data folder, created for this user only. Resolved because the
/// server refuses a profile path that goes through a link.
pub fn folder(data: &Path) -> io::Result<PathBuf> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(data)?;
    data.canonicalize()
}

fn write(data: &Path, saved: &Saved) -> io::Result<()> {
    let data = folder(data)?;
    let part = data.join("connection.part");
    // A leftover file could have wider permissions than a new one.
    fs::remove_file(&part).ok();
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&part)?;
    file.write_all(&serde_json::to_vec_pretty(saved)?)?;
    file.sync_all()?;
    fs::rename(part, data.join(FILE))
}

/// Changes to one saved thing, off the UI thread. The last one asked for wins.
#[derive(Default)]
pub struct Writer {
    asked: u64,
    done: Arc<Mutex<u64>>,
}

impl Writer {
    /// Whether the thing is now as this change or a newer one left it.
    pub fn change(
        &mut self,
        work: impl FnOnce() -> bool + Send + 'static,
    ) -> impl Future<Output = bool> + Send + 'static {
        self.asked += 1;
        let (turn, done) = (self.asked, self.done.clone());
        async move {
            let work = tokio::task::spawn_blocking(move || {
                let Ok(mut done) = done.lock() else {
                    return false;
                };
                // A newer change replaces everything this one would do.
                if *done > turn {
                    return true;
                }
                let ok = work();
                if ok {
                    *done = turn;
                }
                ok
            });
            work.await.unwrap_or(false)
        }
    }

    pub fn save(
        &mut self,
        data: PathBuf,
        saved: Saved,
    ) -> impl Future<Output = bool> + Send + 'static {
        self.change(move || write(&data, &saved).is_ok())
    }

    /// The number of the last change asked for.
    pub fn turn(&self) -> u64 {
        self.asked
    }

    #[cfg(test)]
    pub fn idle(&self) -> bool {
        *self.done.lock().unwrap() == self.asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_file_is_private_and_reads_back() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("app");
        assert_eq!(read(&data).unwrap(), None);
        let saved = Saved {
            way: Some(Way::Address),
            url: "http://127.0.0.1:1".into(),
            generation: 3,
            ..Saved::default()
        };
        write(&data, &saved).unwrap();
        write(&data, &saved).unwrap();
        assert_eq!(read(&data).unwrap(), Some(saved));
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&data), mode(&data.join(FILE))), (0o700, 0o600));
        fs::write(data.join(FILE), "{").unwrap();
        assert!(read(&data).is_err());
    }
}
