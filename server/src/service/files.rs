//! Managed paths never depend on profile names or unquoted shell input.
use anyhow::{Context, Result, ensure};
use std::{
    env,
    fs::{DirBuilder, File, Permissions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) const UNIT: &str = "lil-code.service";
pub(super) const UNIT_TEXT: &str = include_str!("../../linux/lil-code.service");

pub(super) fn uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

pub(super) struct Paths {
    pub(super) home: PathBuf,
    pub(super) runtime_root: PathBuf,
    pub(super) runtime: PathBuf,
    pub(super) root: PathBuf,
    pub(super) unit: PathBuf,
}

pub(super) struct Guard(File);

impl Drop for Guard {
    fn drop(&mut self) {
        // An unrelated child in another thread can briefly inherit the
        // underlying open file description between fork and exec.
        let _ = self.0.unlock();
    }
}

impl Paths {
    pub(super) fn current() -> Result<Self> {
        let home = env::var_os("HOME").map(PathBuf::from).context("Set HOME")?;
        let run = env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .context("Log in to a Linux user session with XDG_RUNTIME_DIR")?;
        if let Some(custom) = env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
            ensure!(
                Path::new(&custom) == home.join(".config"),
                "Use the default XDG_CONFIG_HOME for this service"
            );
        }
        Self::new(home, run)
    }

    pub(super) fn new(home: PathBuf, run: PathBuf) -> Result<Self> {
        check_dir(&home, false)?;
        check_dir(&run, true)?;
        Ok(Self {
            root: home.join(".local/lib/lil-code"),
            unit: home.join(".config/systemd/user").join(UNIT),
            home,
            runtime: run.join("lil-code"),
            runtime_root: run,
        })
    }

    pub(super) fn binary(&self) -> PathBuf {
        self.root.join("lil-code")
    }

    pub(super) fn prepare(&self, create: bool) -> Result<Guard> {
        for chain in [
            [".local", "lib", "lil-code"],
            [".config", "systemd", "user"],
        ] {
            let mut path = self.home.clone();
            for part in chain {
                path.push(part);
                if create
                    && let Err(error) = DirBuilder::new().mode(0o700).create(&path)
                    && error.kind() != io::ErrorKind::AlreadyExists
                {
                    return Err(error.into());
                }
                check_dir(&path, path == self.root)?;
            }
        }
        let lock = File::open(&self.root)?;
        lock.try_lock()
            .context("Another service change is in progress")?;
        if !create {
            ensure!(
                read_private(&self.unit, 8192)? == UNIT_TEXT.as_bytes(),
                "Unexpected systemd unit. Check it before changing this service"
            );
        }
        Ok(Guard(lock))
    }
}

pub(super) fn check_dir(path: &Path, private: bool) -> Result<()> {
    let meta = path
        .symlink_metadata()
        .context("Service directory missing")?;
    let mask = if private { 0o077 } else { 0o022 };
    ensure!(
        path.is_absolute() && meta.is_dir() && meta.uid() == uid() && meta.mode() & mask == 0,
        "Unsafe service directory. Check ownership, symlinks and permissions"
    );
    Ok(())
}

pub(super) fn regular(path: &Path) -> Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "Expected a regular file");
    Ok(file)
}

pub(super) fn read_private(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = regular(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.uid() == uid() && meta.mode() & 0o077 == 0 && meta.nlink() == 1,
        "Refusing insecure service file"
    );
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "Oversized service file");
    Ok(bytes)
}

pub(super) fn publish(path: &Path, mut bytes: impl Read, mode: u32) -> Result<()> {
    let parent = path.parent().context("Missing destination directory")?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    io::copy(&mut bytes, &mut tmp)?;
    tmp.flush()?;
    tmp.as_file()
        .set_permissions(Permissions::from_mode(mode))?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}
