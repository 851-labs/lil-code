//! Keep the provider's output in a disposable home on the destination
//! filesystem. Publish only its regular, private login file, by rename.
//! Lil Code does not read, serialize, overwrite or copy the credential.

use super::{Agent, Error};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs, io,
    os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::TempDir;

pub(super) struct Staging {
    pub(super) home: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) agent: Agent,
    destination: PathBuf,
    directory: TempDir,
    // Two managed profiles may share a Unix user. Serialize their sign-ins
    // before an official CLI can try to claim or cancel a callback port.
    _lock: fs::File,
}

fn ensure_directory(path: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        result => result?,
    }
    trusted(path)
}

fn trusted(path: &Path) -> io::Result<()> {
    let meta = path.symlink_metadata()?;
    if !meta.is_dir()
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o022 != 0
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

fn destination(agent: Agent) -> io::Result<PathBuf> {
    let mut path = std::env::home_dir()
        .ok_or(io::ErrorKind::NotFound)?
        .canonicalize()?;
    trusted(&path)?;
    let (parts, name) = match agent {
        Agent::Codex => (".codex", "auth.json"),
        Agent::Claude => (".local/share/lil-code/claude", ".credentials.json"),
    };
    for part in parts.split('/') {
        path.push(part);
        ensure_directory(&path)?;
    }
    if agent == Agent::Claude {
        lil_code_sandbox::private_dir(&path).map_err(|_| io::ErrorKind::PermissionDenied)?;
    }
    Ok(path.join(name))
}

impl Staging {
    pub(super) fn new(agent: Agent) -> Result<Self, Error> {
        let destination = destination(agent).map_err(|_| Error::Unavailable)?;
        let root = destination.parent().ok_or(Error::Unavailable)?;
        let lock = fs::File::open(root).map_err(|_| Error::Unavailable)?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Error::Busy,
            fs::TryLockError::Error(_) => Error::Unavailable,
        })?;
        match destination.symlink_metadata() {
            Ok(_) => return Err(Error::Occupied),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Unavailable),
        }
        let directory = tempfile::Builder::new()
            .prefix(".sign-in-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(root)
            .map_err(|_| Error::Unavailable)?;
        let home = directory.path().join("home");
        let cwd = directory.path().join("empty");
        for dir in [&home, &cwd, &home.join(".claude")] {
            ensure_directory(dir).map_err(|_| Error::Unavailable)?;
        }
        Ok(Self {
            home,
            cwd,
            agent,
            destination,
            directory,
            _lock: lock,
        })
    }
}

/// The native CLI confirmed the subscription in its private staging home.
/// Dropping this value discards the staged login.
pub struct Verified(pub(super) Staging);

impl Verified {
    /// Publish on the execution host after rechecking membership and account
    /// ownership. The caller must still commit the device-local binding.
    pub fn install(self) -> Result<Installed, Error> {
        let staged = self.0;
        let path = destination(staged.agent).map_err(|_| Error::Unavailable)?;
        let source = staged.home.join(match staged.agent {
            Agent::Codex => ".codex/auth.json",
            Agent::Claude => ".claude/.credentials.json",
        });
        let meta = source.symlink_metadata().map_err(|_| Error::Failed)?;
        if path != staged.destination
            || staged.directory.path().canonicalize().ok().as_deref()
                != Some(staged.directory.path())
            || source.canonicalize().ok().as_ref() != Some(&source)
            || !meta.is_file()
            || meta.nlink() != 1
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o7777 != 0o600
            || meta.len() == 0
        {
            return Err(Error::Failed);
        }
        renameat_with(CWD, &source, CWD, &path, RenameFlags::NOREPLACE).map_err(|error| {
            if error == rustix::io::Errno::EXIST {
                Error::Occupied
            } else {
                Error::Failed
            }
        })?;
        Ok(Installed {
            path,
            identity: (meta.dev(), meta.ino()),
            committed: false,
        })
    }
}

/// Guard against a failed transaction after publishing a native login.
#[must_use]
pub struct Installed {
    path: PathBuf,
    identity: (u64, u64),
    committed: bool,
}

impl Installed {
    /// Keep the published login after committing the local account binding.
    pub fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        if !self.committed
            && self
                .path
                .symlink_metadata()
                .is_ok_and(|m| (m.dev(), m.ino()) == self.identity)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}
