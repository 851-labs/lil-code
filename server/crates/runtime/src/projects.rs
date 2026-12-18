//! Project identity and names replicate. Directory bindings, trust and
//! checkout permissions always belong to the local device.

pub(crate) mod checkout;
pub(crate) mod files;
pub(crate) mod protection;
pub(crate) mod pulls;
pub(crate) mod restore;
mod vcs;

use crate::{
    Change,
    api::Call,
    error::{Error, Result},
    uid,
};
use lil_code_protocol::{
    Bind, Binding, Empty, Project, ProjectId, ProjectUpdate, ProjectView, Projects, Register,
};
use std::path::Path;

impl From<lil_code_projects::Error> for Error {
    fn from(error: lil_code_projects::Error) -> Self {
        use lil_code_projects::Error as ProjectError;
        match error {
            ProjectError::Invalid(message) => Self::invalid(message),
            ProjectError::Missing => Self::missing(),
            ProjectError::Forbidden => Self::forbidden(),
            ProjectError::Internal => Self::internal(),
            conflict => Self::conflict(conflict.code(), conflict.message()),
        }
    }
}

impl Call<'_> {
    pub(crate) fn register(&mut self, p: Register) -> Result<ProjectId> {
        let path = self.folder(&p.path)?;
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
        for project in self.db.list::<Project>("project")? {
            if self
                .db
                .local::<Binding>("binding", &project.project_id)?
                .is_some_and(|b| b.path == path)
            {
                return Err(Error::conflict(
                    "already_registered",
                    "Use project.bind to update a registered folder",
                ));
            }
        }
        let project_id = uid();
        self.db.put(
            "project",
            &project_id,
            &Project {
                project_id: project_id.clone(),
                name,
            },
        )?;
        self.set_binding(project_id, path, p.trusted)
    }

    pub(crate) fn bind(&mut self, p: Bind) -> Result<ProjectId> {
        self.db.get::<Project>("project", &p.project_id)?;
        crate::threads::ensure_idle(self.db, &p.project_id)?;
        self.set_binding(p.project_id, self.folder(&p.path)?, p.trusted)
    }

    pub(crate) fn rename(&mut self, p: ProjectUpdate) -> Result<ProjectId> {
        self.db.get::<Project>("project", &p.project_id)?;
        if p.name.trim().is_empty() || p.name.len() > 200 {
            return Err(Error::invalid("Invalid project name"));
        }
        self.db.put(
            "project",
            &p.project_id,
            &Project {
                project_id: p.project_id.clone(),
                name: p.name,
            },
        )?;
        self.changed = Some(Change::Project(p.project_id.clone()));
        Ok(ProjectId {
            project_id: p.project_id,
        })
    }

    fn folder(&self, path: &str) -> Result<String> {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(Error::invalid("An absolute directory path is required"));
        }
        let p = p
            .canonicalize()
            .map_err(|_| Error::invalid("Cannot open that directory"))?;
        if !p.is_dir() || crate::sandbox::overlaps(&p, &self.db.profile).unwrap_or(true) {
            return Err(Error::invalid(
                "Choose a directory outside the server profile",
            ));
        }
        p.into_os_string()
            .into_string()
            .map_err(|_| Error::invalid("Expected UTF-8 path"))
    }

    fn set_binding(
        &mut self,
        project_id: String,
        path: String,
        trusted: bool,
    ) -> Result<ProjectId> {
        let identity = checkout::identity(Path::new(&path))?;
        let previous = self.db.local::<Binding>("binding", &project_id)?;
        if previous.is_some_and(|b| b.trusted != trusted || b.path != path)
            || self
                .db
                .local::<(u64, u64)>("bindingIdentity", &project_id)?
                != Some(identity)
        {
            crate::terminal::Effect::Rebind(project_id.clone()).defer(self);
            self.db.revoke_checkout_grants(&project_id)?;
        }
        self.db
            .remember("bindingIdentity", &project_id, &identity)?;
        self.db
            .remember("binding", &project_id, &Binding { path, trusted })?;
        self.changed = Some(Change::Project(project_id.clone()));
        Ok(ProjectId { project_id })
    }

    pub(crate) fn projects(&self, _: Empty) -> Result<Projects> {
        let mut projects = vec![];
        for p in self.db.list::<Project>("project")? {
            if !self.grant.permits(&p.project_id) {
                continue;
            }
            let b = self.db.local::<Binding>("binding", &p.project_id)?;
            projects.push(ProjectView {
                project_id: p.project_id,
                name: p.name,
                trusted: b.as_ref().is_some_and(|v| v.trusted),
                path: b.map(|v| v.path),
            });
        }
        Ok(Projects { projects })
    }
}
