//! A native worker sees the CLI login through a Mac symlink or Linux bind
//! mount. Clean up the private worker entry without opening the login.
use rustix::{
    fd::{AsFd, OwnedFd},
    fs::{
        AtFlags, CWD, Dir, FileType, FlockOperation, Mode, OFlags, flock, fstat, openat, statat,
        unlinkat,
    },
    io::{Errno, Result, retry_on_intr},
};
use std::{fs::Permissions, os::unix::fs::PermissionsExt, path::Path};

/// Keep authenticated inspections as short-lived as other probes but use
/// the same recovery layout as a turn. The system temp directory is shared
/// with other processes and must never be searched for abandoned logins.
pub(crate) fn probe_dir(profile: &Path) -> anyhow::Result<tempfile::TempDir> {
    let workers = profile.join("native-workers");
    super::directory(&workers)?;
    let probe = tempfile::Builder::new()
        .prefix(&crate::uid())
        .rand_bytes(0)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(workers)?;
    super::directory(&probe.path().join("home"))?;
    Ok(probe)
}

// Missing, redirected or untrusted directories aren't eligible for cleanup.
// Refuse to launch there without blocking recovery of unrelated threads.
fn private_dir(parent: impl AsFd, name: &Path) -> Result<Option<OwnedFd>> {
    let flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
    let dir = match openat(parent, name, flags, Mode::empty()) {
        Ok(dir) => dir,
        Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::ACCESS) => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = fstat(&dir)?;
    let private = meta.st_uid == rustix::process::geteuid().as_raw() && meta.st_mode & 0o077 == 0;
    Ok(private.then_some(dir))
}

fn unlink_login(dir: &OwnedFd) -> Result<()> {
    let entry = match statat(dir, "auth.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(entry) => entry,
        Err(Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e),
    };
    let disposable = match FileType::from_raw_mode(entry.st_mode) {
        FileType::Symlink => true,
        #[cfg(target_os = "linux")]
        FileType::RegularFile => {
            // Bubblewrap leaves a zero-byte, read-only mount point in the
            // worker home. Never unlink shared files or a populated login.
            let mode = Mode::from_raw_mode(entry.st_mode);
            entry.st_uid == rustix::process::geteuid().as_raw()
                && entry.st_nlink == 1
                && entry.st_size == 0
                && mode.contains(Mode::RUSR)
                && (Mode::RUSR | Mode::RGRP | Mode::ROTH).contains(mode)
        }
        _ => false,
    };
    if disposable {
        unlinkat(dir, "auth.json", AtFlags::empty())?;
    }
    Ok(())
}

// A cancelled spawn_blocking task can outlive its caller. Lock the pinned
// directory before setup and hold the lock through unlink.
// A replacement worker must never install a view that an older guard owns.
fn lock_settings(dir: &OwnedFd) -> Result<()> {
    flock(dir, FlockOperation::NonBlockingLockExclusive)
}

fn release_settings(dir: &OwnedFd) -> Result<()> {
    // A concurrent fork can briefly retain the same open file description
    // before CLOEXEC takes effect. Explicitly unlock after the unlink attempt
    // so a replacement can start even while that descriptor is still open.
    let removed = unlink_login(dir);
    let unlocked = retry_on_intr(|| flock(dir, FlockOperation::Unlock));
    removed.and(unlocked)
}

pub(crate) struct LoginView(OwnedFd);

impl LoginView {
    pub(crate) fn for_home(home: &Path) -> anyhow::Result<Self> {
        let settings = home.join(".codex");
        super::directory(&settings)?;
        let dir = private_dir(CWD, &settings)?.ok_or(Errno::ACCESS)?;
        lock_settings(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for LoginView {
    fn drop(&mut self) {
        let _ = release_settings(&self.0);
    }
}

/// Run only after unlocking the database and taking the exclusive profile
/// lock. A crash bypasses Drop, even when the worker itself is killed.
pub fn recover_logins(profile: &Path) -> Result<()> {
    let Some(workers) = private_dir(CWD, &profile.join("native-workers"))? else {
        return Ok(());
    };
    for entry in Dir::read_from(&workers)? {
        let entry = entry?;
        let Ok(id) = entry.file_name().to_str() else {
            continue;
        };
        if !uuid::Uuid::parse_str(id).is_ok_and(|u| u.to_string() == id) {
            continue;
        }
        let Some(thread) = private_dir(&workers, Path::new(id))? else {
            continue;
        };
        let Some(home) = private_dir(&thread, Path::new("home"))? else {
            continue;
        };
        if let Some(settings) = private_dir(&home, Path::new(".codex"))? {
            match lock_settings(&settings) {
                Ok(()) => release_settings(&settings)?,
                Err(Errno::WOULDBLOCK) => continue,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

#[test]
fn a_duplicated_directory_fd_cannot_delay_reopening_the_worker_home() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    // Model the reference held by another child between fork and exec.
    // No actual provider, credential or subprocess is needed.
    let first = LoginView::for_home(&home).unwrap();
    let inherited = first.0.try_clone().unwrap();
    drop(first);
    let replacement = LoginView::for_home(&home).unwrap();
    drop(inherited);
    assert!(LoginView::for_home(&home).is_err());
    drop(replacement);
    assert!(LoginView::for_home(&home).is_ok());
}
