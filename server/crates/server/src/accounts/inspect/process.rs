//! Short-lived probe processes. Metadata commands always run offline
//! without access to a native login. Callers select an explicit launcher
//! for authenticated checks.

use std::{
    fs::Permissions,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use crate::sandbox;
use anyhow::{Context, ensure};
use lil_code_protocol::InspectionStatus as Status;
use tokio::{
    io::AsyncReadExt,
    process::{Child, Command},
    time::timeout,
};
use zeroize::Zeroizing;

const METADATA_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_TEXT: u64 = 128 * 1024;

/// Fresh directories for each process. Even metadata commands cannot leave
/// settings or plugins where the authenticated command would pick them up.
pub(super) struct Session {
    pub(super) child: Child,
    #[cfg(target_os = "macos")]
    _group: crate::worker::Group,
    _home: tempfile::TempDir,
    _cwd: tempfile::TempDir,
    pub(super) cwd: PathBuf,
}

fn temporary() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir()
}

impl Session {
    pub(super) fn spawn(
        stdin: Stdio,
        build: impl FnOnce(&Path, &Path) -> anyhow::Result<Command>,
    ) -> anyhow::Result<Self> {
        Self::spawn_in(temporary()?, stdin, build)
    }

    pub(super) fn spawn_in(
        home: tempfile::TempDir,
        stdin: Stdio,
        build: impl FnOnce(&Path, &Path) -> anyhow::Result<Command>,
    ) -> anyhow::Result<Self> {
        let cwd = temporary()?;
        let path = cwd.path().canonicalize()?;
        let mut cmd = build(&home.path().canonicalize()?, &path)?;
        #[cfg(target_os = "macos")]
        cmd.process_group(0);
        let child = cmd
            .kill_on_drop(true)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        #[cfg(target_os = "macos")]
        let group = crate::worker::Group::watch(child.id().context("No process")?)?;
        Ok(Self {
            child,
            #[cfg(target_os = "macos")]
            _group: group,
            _home: home,
            _cwd: cwd,
            cwd: path,
        })
    }

    pub(super) async fn capture(mut self) -> anyhow::Result<(ExitStatus, Zeroizing<Vec<u8>>)> {
        let mut bytes = Zeroizing::new(Vec::new());
        self.child
            .stdout
            .take()
            .context("Missing output")?
            .take(MAX_TEXT + 1)
            .read_to_end(&mut bytes)
            .await?;
        ensure!(bytes.len() as u64 <= MAX_TEXT);
        Ok((self.child.wait().await?, bytes))
    }
}

pub(super) fn display_path(path: &Path) -> Option<String> {
    let display = std::env::home_dir()
        .and_then(|home| path.strip_prefix(home).ok())
        .map_or_else(|| path.to_owned(), |tail| Path::new("~").join(tail));
    display
        .to_str()
        .filter(|s| !s.contains(char::is_control))
        .map(str::to_owned)
}

pub(super) async fn metadata(path: &Path, args: &[&str]) -> Result<Zeroizing<Vec<u8>>, Status> {
    let read = async {
        let session = Session::spawn(Stdio::null(), |home, cwd| {
            let mut cmd = sandbox::command(path, sandbox::Launch::Inspect, cwd, home)?;
            cmd.args(args);
            Ok(cmd)
        })?;
        session.capture().await
    };
    match timeout(METADATA_TIMEOUT, read).await {
        Ok(Ok((status, bytes))) if status.success() => Ok(bytes),
        Ok(_) => Err(Status::ProbeFailed),
        Err(_) => Err(Status::TimedOut),
    }
}

pub(super) async fn version(path: &Path, args: &[&str]) -> Result<String, Status> {
    if !path.is_absolute()
        || !path
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    {
        return Err(Status::InvalidExecutable);
    }
    let bytes = metadata(path, args).await?;
    parse_version(&bytes).ok_or(Status::ProbeFailed)
}

pub(super) fn parse_version(bytes: &[u8]) -> Option<String> {
    let line = std::str::from_utf8(bytes).ok()?.lines().next()?;
    let mut words = line.split_ascii_whitespace();
    let first = words.next()?;
    let version = match first {
        "codex-cli" | "opencode" | "claude" => words.next()?,
        token => token,
    }
    .trim_start_matches('v')
    .split(['-', '+'])
    .next()?;
    let mut parts = version.split('.');
    for _ in 0..3 {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    parts.next().is_none().then(|| version.into())
}
