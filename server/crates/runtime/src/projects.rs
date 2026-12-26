//! Project identity and names replicate. Directory bindings, trust and
//! checkout permissions always belong to the local device.

pub(crate) mod checkout;
pub(crate) mod files;
pub(crate) mod protection;
pub(crate) mod pulls;
pub(crate) mod restore;
pub(crate) mod vcs;

use crate::{
    Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
    terminal, uid,
};
use miso_protocol::{
    Bind, Binding, Empty, Grant, Project, ProjectId, ProjectUpdate, ProjectView, Projects, Register,
};
use miso_store::kinds;
use std::path::Path;

pub(crate) fn register(db: &Db, p: Register) -> Result<Pending<ProjectId>> {
    let path = folder(db.profile(), &p.path)?;
    let name = p.name.unwrap_or_else(|| {
        Path::new(&path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    if name.trim().is_empty() || name.len() > 200 {
        return Err(Error::invalid("Choose a short nonempty project name"));
    }
    for project in db.list(kinds::PROJECT)? {
        if db
            .read_local(kinds::BINDING, &project.project_id)?
            .is_some_and(|b| b.path == path)
        {
            return Err(Error::conflict(
                "already_registered",
                "Use project.bind to update a registered folder",
            ));
        }
    }
    let project_id = uid();
    db.write(
        kinds::PROJECT,
        &project_id,
        &Project {
            project_id: project_id.clone(),
            name,
        },
    )?;
    set_binding(db, project_id, path, p.trusted)
}

pub(crate) fn bind(db: &Db, p: Bind) -> Result<Pending<ProjectId>> {
    db.read(kinds::PROJECT, &p.project_id)?;
    crate::threads::ensure_idle(db, &p.project_id)?;
    set_binding(db, p.project_id, folder(db.profile(), &p.path)?, p.trusted)
}

pub(crate) fn rename(db: &Db, p: ProjectUpdate) -> Result<Pending<ProjectId>> {
    db.read(kinds::PROJECT, &p.project_id)?;
    if p.name.trim().is_empty() || p.name.len() > 200 {
        return Err(Error::invalid("Invalid project name"));
    }
    db.write(
        kinds::PROJECT,
        &p.project_id,
        &Project {
            project_id: p.project_id.clone(),
            name: p.name,
        },
    )?;
    Ok(changed(p.project_id))
}

fn changed(project_id: String) -> Pending<ProjectId> {
    Pending::new(ProjectId {
        project_id: project_id.clone(),
    })
    .notify(Change::Project(project_id))
}

fn folder(profile: &Path, path: &str) -> Result<String> {
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(Error::invalid("An absolute directory path is required"));
    }
    let p = p
        .canonicalize()
        .map_err(|_| Error::invalid("Cannot open that directory"))?;
    #[cfg(target_os = "linux")]
    if crate::sandbox::overlaps_claude_login(&p) {
        return Err(Error::forbidden());
    }
    if !p.is_dir() || crate::sandbox::overlaps(&p, profile).unwrap_or(true) {
        return Err(Error::invalid(
            "Choose a directory outside the server profile",
        ));
    }
    p.into_os_string()
        .into_string()
        .map_err(|_| Error::invalid("Expected UTF-8 path"))
}

fn set_binding(
    db: &Db,
    project_id: String,
    path: String,
    trusted: bool,
) -> Result<Pending<ProjectId>> {
    let identity = checkout::identity(Path::new(&path))?;
    let previous = db.read_local(kinds::BINDING, &project_id)?;
    let existing = previous.is_some();
    let rebind = previous.is_some_and(|b| b.trusted != trusted || b.path != path)
        || db.read_local(kinds::BINDING_IDENTITY, &project_id)? != Some(identity);
    if rebind {
        db.revoke_checkout_grants(&project_id)?;
    }
    db.write_local(kinds::BINDING_IDENTITY, &project_id, &identity)?;
    db.write_local(kinds::BINDING, &project_id, &Binding { path, trusted })?;
    // An unchanged binding still refreshes the project. Only an authority
    // change invalidates the project's running terminals after commit.
    if rebind {
        let pending = changed(project_id.clone()).defer(terminal::Effect::Rebind(project_id));
        Ok(if existing {
            pending.authority_changed()
        } else {
            pending
        })
    } else {
        Ok(changed(project_id))
    }
}

pub(crate) fn list(db: &Db, grant: &Grant, _: Empty) -> Result<Projects> {
    let mut projects = vec![];
    for p in db.list(kinds::PROJECT)? {
        if !grant.permits(&p.project_id) {
            continue;
        }
        let b = db.read_local(kinds::BINDING, &p.project_id)?;
        projects.push(ProjectView {
            project_id: p.project_id,
            name: p.name,
            trusted: b.as_ref().is_some_and(|v| v.trusted),
            path: b.map(|v| v.path),
        });
    }
    Ok(Projects { projects })
}
