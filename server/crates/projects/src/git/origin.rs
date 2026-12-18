//! Local origin and ref verification only. Never run a remote transport.
use super::{checked, git, repository as is_repository};
use crate::{Checkout, Error, Result};
use std::{path::Path, time::Instant};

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

impl Checkout {
    /// Verify one exact GitHub origin using only local Git metadata. Reject
    /// rewrites, extra URLs and worktrees from a different repository.
    pub fn check_github_origin(
        &self,
        source: &Checkout,
        repository: &str,
        deadline: Instant,
    ) -> Result<()> {
        self.verify_root()?;
        source.verify_root()?;
        let dir = &self.path;
        if !is_repository(dir, deadline)? {
            return Err(Error::RepositoryMismatch);
        }
        let run = |cwd: &Path, args: &[&str]| checked(git(cwd).args(args), deadline);
        if dir != &source.path {
            let args = &["rev-parse", "--path-format=absolute", "--git-common-dir"];
            if !is_repository(&source.path, deadline)?
                || run(dir, args)? != run(&source.path, args)?
            {
                return Err(Error::RepositoryMismatch);
            }
        }
        // Validate the configured value and Git's resolved fetch and push
        // addresses. A second URL or a rewrite to a different host fails closed.
        for args in [
            &["config", "--no-includes", "--get-all", "remote.origin.url"][..],
            &["remote", "get-url", "--all", "origin"],
            &["remote", "get-url", "--all", "--push", "origin"],
        ] {
            if !matches_origin(
                repository,
                &run(dir, args).map_err(|_| Error::RepositoryMismatch)?,
            ) {
                return Err(Error::RepositoryMismatch);
            }
        }
        Ok(())
    }

    /// Recheck both the matching origin and the exact local branch and commit
    /// before the caller performs an explicitly authorized publication.
    pub fn check_github_head(
        &self,
        source: &Checkout,
        repository: &str,
        branch_name: &str,
        expected: &str,
        deadline: Instant,
    ) -> Result<()> {
        self.check_github_origin(source, repository, deadline)?;
        let run = |args: &[&str]| {
            checked(git(&self.path).args(args), deadline).map_err(|_| Error::StaleHead)
        };
        let branch = run(&["symbolic-ref", "-q", "HEAD"])?;
        let head = run(&["rev-parse", "--verify", "HEAD^{commit}"])?;
        if branch != format!("refs/heads/{}\n", branch_name).as_bytes()
            || head.strip_suffix(b"\n") != Some(expected.as_bytes())
        {
            return Err(Error::StaleHead);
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
