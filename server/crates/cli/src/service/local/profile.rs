//! The directory lock covers launch and remains with the child through exit.
//! The store's independent server.lock also protects foreground and older builds.

use super::super::files::{regular, uid};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, DirBuilder, File, Metadata, TryLockError},
    io,
    os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt},
    path::Path,
};
use tokio::net::{UnixListener, UnixStream};

const SOCKET: &str = "service.sock";

pub(super) struct Profile(File);

pub(super) enum State {
    Vacant,
    Stale(Socket),
    Occupied,
    Starting,
    Live(UnixStream),
}

impl Profile {
    pub(super) fn enter(path: &Path, create: bool) -> Result<Option<Self>> {
        ensure!(path.is_absolute(), "Use an absolute profile path");
        if create {
            DirBuilder::new().mode(0o700).recursive(true).create(path)?;
        }
        let dir = match File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(dir) => dir,
            Err(e) if !create && e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let metadata = dir.metadata()?;
        ensure!(
            metadata.is_dir() && private(&metadata),
            "Expected a private profile owned by you"
        );
        // Only the dedicated CLI command changes directory. Relative socket
        // names fit sockaddr_un even in deeply nested macOS profile paths.
        rustix::process::fchdir(&dir)?;
        Ok(Some(Self(dir)))
    }

    pub(super) fn into_gate(self) -> File {
        self.0
    }

    pub(super) fn inherited(dir: File) -> Result<Self> {
        let cwd = fs::metadata(".")?;
        let meta = dir.metadata()?;
        ensure!(
            meta.is_dir() && private(&meta) && same(&meta, &cwd) && available(&dir)?,
            "Missing private launch lock"
        );
        Ok(Self(dir))
    }

    pub(super) async fn inspect(&self) -> Result<State> {
        let vacant = available(&self.0)?;
        let socket = Socket::present()?;
        if socket.is_some() {
            match UnixStream::connect(SOCKET).await {
                Ok(stream) => {
                    ensure!(
                        !vacant && stream.peer_cred()?.uid() == uid() && store_in_use()?,
                        "Unexpected service owner"
                    );
                    return Ok(State::Live(stream));
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !vacant {
            return Ok(State::Starting);
        }
        if store_in_use()? {
            return Ok(State::Occupied);
        }
        Ok(socket.map_or(State::Vacant, State::Stale))
    }
}

fn available(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

fn store_in_use() -> Result<bool> {
    let path = Path::new("server.lock");
    match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
        Ok(meta) => ensure!(meta.is_file(), "Unexpected profile lock"),
    }
    let lock = regular(path)?;
    let meta = lock.metadata()?;
    ensure!(private(&meta) && meta.nlink() == 1, "Unsafe profile lock");
    Ok(!available(&lock)?)
}

fn private(meta: &Metadata) -> bool {
    meta.uid() == uid() && meta.mode() & 0o077 == 0
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[derive(Clone)]
pub(super) struct Socket(Metadata);

impl Socket {
    fn present() -> Result<Option<Self>> {
        let meta = match fs::symlink_metadata(SOCKET) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.file_type().is_socket() && private(&meta) && meta.nlink() == 1,
            "Unsafe service socket"
        );
        Ok(Some(Self(meta)))
    }

    pub(super) fn bind() -> Result<(UnixListener, Self)> {
        let listener = UnixListener::bind(SOCKET)?;
        let socket = Self::present()?.context("Missing service socket")?;
        Ok((listener, socket))
    }

    pub(super) fn verify(&self) -> Result<()> {
        let current = Self::present()?.context("Service socket disappeared")?;
        ensure!(same(&self.0, &current.0), "Service socket changed");
        Ok(())
    }

    pub(super) fn remove(self) -> Result<()> {
        self.verify()?;
        Ok(fs::remove_file(SOCKET)?)
    }
}
