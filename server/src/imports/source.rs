//! Check the owner's selection before opening a file. Only ordinary files
//! below the chosen provider's history root may supply transcript text.

use super::{format_error, preview, project_error, stale};
use crate::{Error, Result, db::Db, threads::identity};
use lil_code_protocol::{
    Binding, ImportSession, PreviewSession, Project, SessionPreview, SessionSource,
};
use rustix::fs::{Mode, OFlags, open, openat};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs::File,
    io::Read,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};
use zeroize::Zeroizing;

const MAX_FILE: usize = 16 * 1024 * 1024;

fn source_error() -> Error {
    Error::invalid("Choose an owned .jsonl file without links in the provider session directory")
}

#[derive(PartialEq)]
struct BoundProject {
    directory: String,
    identity: (u64, u64),
}

pub(crate) struct Selection {
    input: PreviewSession,
    project: BoundProject,
}

pub(crate) struct Draft {
    preview: SessionPreview,
    project: BoundProject,
}

fn trusted_project(db: &Db, id: &str) -> Result<BoundProject> {
    db.get::<Project>("project", id)?;
    let binding = db
        .local::<Binding>("binding", id)?
        .ok_or_else(project_error)?;
    if !binding.trusted {
        return Err(Error::conflict("untrusted", "Project requires local trust"));
    }
    let path = Path::new(&binding.path);
    let source = identity(path)?;
    if db.local::<(u64, u64)>("bindingIdentity", id)? != Some(source)
        || path.canonicalize().ok().as_deref() != Some(path)
    {
        return Err(project_error());
    }
    Ok(BoundProject {
        directory: binding.path,
        identity: source,
    })
}

/// Called after the API's admin check. A receipt can be replayed even if the
/// original file is gone. The common dispatcher checks the request fingerprint.
pub(crate) fn select(db: &Db, method: &str, params: &Value) -> Result<Option<Selection>> {
    let invalid = |_| Error::invalid("Request does not match input schema");
    let input = match method {
        "session.preview" => PreviewSession::deserialize(params).map_err(invalid)?,
        "session.import" => {
            let request = ImportSession::deserialize(params).map_err(invalid)?;
            let replay: bool = db.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM receipts WHERE client='owner' AND request=?)",
                [&request.request_id],
                |row| row.get(0),
            )?;
            if replay {
                return Ok(None);
            }
            confirmed_input(request)?
        }
        _ => return Ok(None),
    };
    let project = trusted_project(db, &input.project_id)?;
    Ok(Some(Selection { input, project }))
}

fn confirmed_input(request: ImportSession) -> Result<PreviewSession> {
    if !request.confirm_shared {
        return Err(Error::invalid(
            "Confirm sharing the reviewed text with all paired devices",
        ));
    }
    if request.request_id.trim().is_empty()
        || request.request_id.len() > 128
        || blake3::Hash::from_hex(&request.preview_digest).is_err()
    {
        return Err(Error::invalid(
            "Provide a request ID and the digest from session.preview",
        ));
    }
    Ok(PreviewSession {
        project_id: request.project_id,
        source: request.source,
        path: request.path,
    })
}

impl Selection {
    /// Called without a database lock. Both preview and import read afresh.
    pub(crate) fn read(self) -> Result<Draft> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.parent().is_some())
            .ok_or_else(source_error)?;
        let path = session_path(&home, &self.input)?;
        let file = open_session(&home, &path)?;
        let body = read_file(file)?;
        let preview = preview::build(&self.input, &self.project.directory, &home, &body)?;
        Ok(Draft {
            preview,
            project: self.project,
        })
    }
}

impl Draft {
    /// Compare both the binding and directory identity after reacquiring the lock.
    pub(super) fn verify(self, db: &Db, project_id: &str) -> Result<SessionPreview> {
        if trusted_project(db, project_id)? != self.project {
            return Err(stale());
        }
        Ok(self.preview)
    }
}

fn session_path(home: &Path, input: &PreviewSession) -> Result<PathBuf> {
    let root = match input.source {
        SessionSource::Codex => ".codex/sessions",
        SessionSource::Claude => ".claude/projects",
    };
    let path = Path::new(&input.path);
    if input.path.len() > 4096 || path.extension().is_none_or(|s| s != "jsonl") {
        return Err(source_error());
    }
    if path.is_relative() {
        return Ok(Path::new(root).join(path));
    }
    let path = path.strip_prefix(home).map_err(|_| source_error())?;
    let archived = matches!(input.source, SessionSource::Codex)
        && path.starts_with(".codex/archived_sessions");
    if !path.starts_with(root) && !archived {
        return Err(source_error());
    }
    Ok(path.to_owned())
}

/// Resolve one normal component at a time against already-open directories.
/// Replacing a parent with a symlink cannot redirect the next open.
fn open_session(home: &Path, path: &Path) -> Result<File> {
    let flags =
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY;
    let mut fd =
        open(home, flags | OFlags::DIRECTORY, Mode::empty()).map_err(|_| source_error())?;
    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return Err(source_error());
        };
        let flags = if parts.peek().is_some() {
            flags | OFlags::DIRECTORY
        } else {
            flags
        };
        fd = openat(&fd, name, flags, Mode::empty()).map_err(|_| source_error())?;
    }
    Ok(File::from(fd))
}

fn read_file(file: File) -> Result<Zeroizing<String>> {
    let before = file.metadata().map_err(|_| source_error())?;
    if !before.is_file()
        || before.nlink() != 1
        || before.uid() != rustix::process::geteuid().as_raw()
        || before.mode() & 0o022 != 0
    {
        return Err(source_error());
    }
    if before.len() > MAX_FILE as u64 {
        return Err(Error::invalid("Session file exceeds 16 MiB"));
    }
    let mut body = Zeroizing::new(String::new());
    (&file)
        .take(MAX_FILE as u64 + 1)
        .read_to_string(&mut body)
        .map_err(|_| format_error())?;
    let after = file.metadata().map_err(|_| source_error())?;
    if body.len() as u64 != before.len()
        || after.len() != before.len()
        || after.mtime() != before.mtime()
        || after.mtime_nsec() != before.mtime_nsec()
        || after.nlink() != 1
    {
        return Err(stale());
    }
    Ok(body)
}
