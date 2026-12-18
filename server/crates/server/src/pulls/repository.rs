//! Resolve the owner's trusted checkout and verify local Git state without remote access.
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use lil_code_protocol::{CreatePull, Grant};

use super::{stale, wrong_repo};
use crate::{App, Error, Result, api::Call, checkout, db::Db, git, threads};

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

fn matches_origin(repository: &str, remote: &[u8]) -> bool {
    let Some(url) = std::str::from_utf8(remote)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
    else {
        return false;
    };
    [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .any(|prefix| {
        url.strip_prefix(prefix).is_some_and(|path| {
            path.strip_suffix(".git")
                .unwrap_or(path)
                .eq_ignore_ascii_case(repository)
        })
    })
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
    root: PathBuf,
    folder: PathBuf,
    identity: (u64, u64),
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
        let call = Call {
            app,
            db,
            grant,
            changed: None,
            effect: None,
            welcome: None,
            session: None,
        };
        let root = checkout::resolve(&call, project, None, false)?;
        let folder = checkout::resolve(&call, project, thread, write)?;
        let identity = threads::identity(&folder)?;
        Ok(Self {
            root,
            folder,
            identity,
        })
    }

    // Git operations may block. Keep both checks outside the profile lock.
    pub(super) fn check_origin(&self, repository: &str, deadline: Instant) -> Result<()> {
        let dir = &self.folder;
        if !git::repository(dir, deadline)? {
            return Err(wrong_repo());
        }
        let run = |cwd: &Path, args: &[&str]| git::checked(git::git(cwd).args(args), deadline);
        if dir != &self.root {
            let args = &["rev-parse", "--path-format=absolute", "--git-common-dir"];
            if !git::repository(&self.root, deadline)? || run(dir, args)? != run(&self.root, args)?
            {
                return Err(wrong_repo());
            }
        }
        // Validate the configured value and Git's resolved fetch and push
        // addresses. A second URL or a rewrite to a different host fails closed.
        for args in [
            &["config", "--no-includes", "--get-all", "remote.origin.url"][..],
            &["remote", "get-url", "--all", "origin"],
            &["remote", "get-url", "--all", "--push", "origin"],
        ] {
            if !matches_origin(repository, &run(dir, args).map_err(|_| wrong_repo())?) {
                return Err(wrong_repo());
            }
        }
        Ok(())
    }

    pub(super) fn check_head(&self, request: &CreatePull, deadline: Instant) -> Result<()> {
        self.check_origin(&request.repository, deadline)?;
        let run = |args: &[&str]| {
            git::checked(git::git(&self.folder).args(args), deadline).map_err(|_| stale())
        };
        let branch = run(&["symbolic-ref", "-q", "HEAD"])?;
        let head = run(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        if branch != format!("refs/heads/{}\n", request.head).as_bytes()
            || head.strip_suffix(b"\n") != Some(request.expected_head.as_bytes())
        {
            return Err(stale());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::matches_origin;

    #[test]
    fn accept_only_one_unambiguous_github_origin() {
        for url in [
            "git@github.com:Example/Sample.git",
            "ssh://git@github.com/example/sample.git",
            "https://github.com/example/sample",
        ] {
            assert!(matches_origin(
                "example/sample",
                format!("{url}\n").as_bytes()
            ));
        }
        for url in [
            "https://github.com:443/example/sample",
            "ssh://git@example.invalid/example/sample",
            "https://github.com@example.invalid/example/sample",
            "https://user@github.com/example/sample",
            "https://github.com/example/sample.git?query",
            "git@github.com:example/sample.git\nhttps://github.com/example/sample.git",
            "ext::github.com/example/sample",
        ] {
            assert!(!matches_origin(
                "example/sample",
                format!("{url}\n").as_bytes()
            ));
        }
    }
}
