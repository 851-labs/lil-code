//! Resolve device-local checkout authority for both workers and public APIs.
//! A replicated project or thread never carries a usable host path.
use crate::{Error, Result, db::Db, sandbox, terminal, threads::busy};
use miso_protocol::{Access as ThreadAccess, Grant, Location, Thread};
use miso_store::kinds;
use std::path::{Path, PathBuf};

pub(crate) use miso_projects::identity;
use miso_projects::{Checkout, Error as ProjectError, Identity};

/// Authority for one local checkout operation under the profile lock.
/// The registry lets writers exclude overlapping live terminals.
pub(crate) struct Access<'a> {
    pub(crate) db: &'a Db,
    pub(crate) grant: &'a Grant,
    pub(crate) terminals: &'a terminal::Registry,
}

impl Access<'_> {
    /// A project-wide grant includes all its threads. An account restriction
    /// also applies when a client names a checkout through a thread ID.
    pub(crate) fn permits_thread(&self, project: &str, thread: &Thread) -> bool {
        thread.project_id.as_deref() == Some(project)
            && self
                .grant
                .permits_thread(Some(project), thread.account_id.as_deref())
    }
}

pub(crate) fn absent() -> Error {
    ProjectError::CheckoutUnavailable.into()
}

pub(crate) fn directory(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if !p.is_dir() || p.canonicalize().ok().as_deref() != Some(p) {
        return Err(absent());
    }
    Ok(p.to_path_buf())
}

pub(crate) fn root(db: &Db, project: &str) -> Result<(PathBuf, Identity)> {
    db.read(kinds::PROJECT, project)?;
    let binding = db.read_local(kinds::BINDING, project)?.ok_or_else(absent)?;
    if !binding.trusted {
        return Err(Error::conflict("untrusted", "Project requires local trust"));
    }
    let path = directory(&binding.path)?;
    let key = identity(&path)?;
    if db.read_local(kinds::BINDING_IDENTITY, project)? != Some(key)
        || sandbox::overlaps(&path, db.profile()).unwrap_or(true)
    {
        return Err(absent());
    }
    #[cfg(target_os = "linux")]
    if sandbox::overlaps_claude_login(&path) {
        return Err(Error::forbidden());
    }
    if std::env::home_dir()
        .and_then(|home| home.canonicalize().ok())
        .is_some_and(|home| sandbox::contains(&path, &home).unwrap_or(true))
        || path.iter().any(|part| {
            matches!(
                part.to_string_lossy().to_ascii_lowercase().as_str(),
                ".git"
                    | ".svn"
                    | ".hg"
                    | ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".kube"
                    | ".codex"
                    | ".claude"
                    | ".opencode"
                    | ".gemini"
                    | ".antigravity"
                    | ".miso"
                    | ".lil-code"
                    | "keychains"
            )
        })
    {
        return Err(Error::forbidden());
    }
    Ok((path, key))
}

pub(crate) fn current(db: &Db, thread: &Thread, root: &Path) -> Result<PathBuf> {
    let id = &thread.thread_id;
    if thread.project_id.is_none() || thread.owner_id != db.id() || thread.imported.is_some() {
        return Err(Error::forbidden());
    }
    let source = identity(root)?;
    if db.read_local(kinds::SOURCE, id)? != Some(source) {
        return Err(absent());
    }
    let path = directory(
        db.read_local(kinds::CHECKOUT, id)?
            .ok_or_else(absent)?
            .to_str()
            .ok_or_else(absent)?,
    )?;
    let key = identity(&path)?;
    if db.read_local(kinds::CHECKOUT_IDENTITY, id)? != Some(key) {
        return Err(absent());
    }
    match thread.location {
        Location::Local if path == root && key == source => {}
        Location::NewWorktree { .. } if thread.base_commit.is_some() => {
            // A fork or read-only child can share the original thread's worktree.
            let owner = path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(absent)?;
            if path.parent() != Some(&db.profile().join("worktrees"))
                || !uuid::Uuid::parse_str(owner).is_ok_and(|v| v.to_string() == owner)
            {
                return Err(absent());
            }
            let original = db.read(kinds::THREAD, owner)?;
            if original.project_id != thread.project_id
                || original.account_id != thread.account_id
                || original.owner_id != db.id()
                || !matches!(original.location, Location::NewWorktree { .. })
                || db
                    .read_local(kinds::CHECKOUT, owner)?
                    .as_deref()
                    .and_then(Path::to_str)
                    != path.to_str()
                || db.read_local(kinds::CHECKOUT_IDENTITY, owner)? != Some(key)
                || db.read_local(kinds::SOURCE, owner)? != Some(source)
            {
                return Err(absent());
            }
        }
        _ => return Err(absent()),
    }
    Ok(path)
}

pub(crate) fn resolve(
    access: &Access<'_>,
    project: &str,
    thread: Option<&str>,
    write: bool,
) -> Result<PathBuf> {
    if !access.grant.permits(project)
        || (!access.grant.allows("admin") && access.grant.project_id.as_deref() != Some(project))
    {
        return Err(Error::forbidden());
    }
    let (root, _) = root(access.db, project)?;
    let path = if let Some(id) = thread {
        let t = access.db.read(kinds::THREAD, id)?;
        if !access.permits_thread(project, &t) {
            return Err(Error::forbidden());
        }
        current(access.db, &t, &root)?
    } else {
        root
    };
    if write {
        if terminal::overlaps(access.terminals, &path)? {
            return Err(busy());
        }
        for other in access.db.list(kinds::THREAD)? {
            // A conversation with no project access has no live checkout.
            // A prior turn's saved checkout identity is only for future reuse.
            if other.owner_id != access.db.id()
                || !other.status.active()
                || other.access == ThreadAccess::None
            {
                continue;
            }
            let active = access
                .db
                .read_local(kinds::CHECKOUT, &other.thread_id)?
                .ok_or_else(busy)?;
            // Setup can have an exclusive, reserved worktree name before
            // there is a directory to compare. Its source Git metadata is busy.
            if other.project_id.as_deref() == Some(project)
                && other.base_commit.is_none()
                && matches!(other.location, Location::NewWorktree { .. })
                || sandbox::overlaps(&path, &active).unwrap_or(true)
            {
                return Err(busy());
            }
        }
    }
    Ok(path)
}

/// Resolve authority first, then bind the filesystem handle to the inode
/// recorded by the owner when the project or worktree was registered.
pub(crate) fn trusted(
    access: &Access<'_>,
    project: &str,
    thread: Option<&str>,
    write: bool,
) -> Result<Checkout> {
    let path = resolve(access, project, thread, write)?;
    bound(access.db, path, project, thread)
}

/// A worker already admitted under the profile lock uses the same binding.
pub(crate) fn bound(
    db: &Db,
    path: PathBuf,
    project: &str,
    thread: Option<&str>,
) -> Result<Checkout> {
    let expected = match thread {
        Some(id) => db.read_local(kinds::CHECKOUT_IDENTITY, id)?,
        None => db.read_local(kinds::BINDING_IDENTITY, project)?,
    }
    .ok_or(ProjectError::FileUnavailable)?;
    Ok(Checkout::open(path, expected)?)
}
