//! Resolve the owner's trusted checkout and verify local Git state without remote access.
use std::{sync::Arc, time::Instant};

use lil_code_protocol::{CreatePull, Grant};

use crate::{App, Error, Result, db::Db, projects::checkout};
use lil_code_projects::Checkout as Root;

pub(super) fn parts(repository: &str) -> Result<(&str, &str)> {
    let valid = |s: &str, extra: &str| {
        s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(b as char))
    };
    repository
        .split_once('/')
        .filter(|(owner, repo)| {
            (1..=39).contains(&owner.len())
                && valid(owner, "-")
                && !owner.starts_with('-')
                && !owner.ends_with('-')
                && (1..=100).contains(&repo.len())
                && !matches!(*repo, "." | "..")
                && valid(repo, "-_.")
        })
        .ok_or(Error::invalid("Expected a GitHub owner/repository"))
}

pub(super) fn valid_branch(s: &str) -> bool {
    (1..=250).contains(&s.len())
        && s != "HEAD"
        && !s.starts_with('-')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
        && s.split('/')
            .all(|t| !t.is_empty() && !t.starts_with('.') && !t.ends_with(".lock"))
}

pub(super) fn valid_oid(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(PartialEq)]
pub(super) struct Checkout {
    root: Root,
    folder: Root,
}

impl Checkout {
    pub(super) fn resolve(
        app: &Arc<App>,
        db: &Db,
        grant: &Grant,
        project: &str,
        thread: Option<&str>,
        write: bool,
    ) -> Result<Self> {
        if grant.client_id != "owner" || !grant.allows("admin") {
            return Err(Error::forbidden());
        }
        if app.shutdown.is_cancelled() {
            return Err(Error::conflict("stopping", "Server is stopping"));
        }
        let access = checkout::Access {
            db,
            grant,
            terminals: &app.terminals,
        };
        let root = checkout::trusted(&access, project, None, false)?;
        let folder = checkout::trusted(&access, project, thread, write)?;
        Ok(Self { root, folder })
    }

    // Git operations may block. Keep both checks outside the profile lock.
    pub(super) fn check_origin(&self, repository: &str, deadline: Instant) -> Result<()> {
        Ok(self
            .folder
            .check_github_origin(&self.root, repository, deadline)?)
    }

    pub(super) fn check_head(&self, request: &CreatePull, deadline: Instant) -> Result<()> {
        Ok(self.folder.check_github_head(
            &self.root,
            &request.repository,
            &request.head,
            &request.expected_head,
            deadline,
        )?)
    }
}
