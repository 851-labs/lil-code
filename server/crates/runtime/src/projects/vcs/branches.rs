//! Local branches only. Creation pins the reviewed HEAD and never switches.
//! Switching requires a clean checkout, including hidden protected paths.
use super::{Checkout, Review, repository::oid, stale};
use crate::{
    Error, Result,
    projects::git::{self, checked, unavailable},
};
use lil_code_protocol::{GitBranch, GitBranches};

impl Checkout {
    pub(super) fn branches(&self) -> Result<GitBranches> {
        let head = git::head(&self.root, self.deadline)?;
        let branches = self.tips()?;
        let symbolic = git::run(
            self.command()
                .args(["symbolic-ref", "--quiet", "--no-recurse", "HEAD"]),
            4096,
            self.deadline,
        )?;
        let branch = match symbolic.status.code() {
            Some(0) if !symbolic.truncated => {
                let name = std::str::from_utf8(&symbolic.bytes)
                    .map_err(|_| unavailable())?
                    .trim_end()
                    .strip_prefix("refs/heads/")
                    .ok_or_else(unavailable)?;
                if branches.iter().find(|b| b.name == name).map(|b| &b.head) != head.as_ref() {
                    return Err(stale());
                }
                Some(name.to_owned())
            }
            Some(1) if head.is_some() => None,
            _ => return Err(unavailable()),
        };
        Ok(GitBranches {
            branch,
            head,
            branches,
        })
    }

    fn tips(&self) -> Result<Vec<GitBranch>> {
        let raw = checked(
            self.command().args([
                "for-each-ref",
                "--sort=refname",
                "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(symref)",
                "refs/heads/",
            ]),
            self.deadline,
        )?;
        let mut branches = vec![];
        for row in std::str::from_utf8(&raw)
            .map_err(|_| unavailable())?
            .lines()
        {
            let fields = row.split('\0').collect::<Vec<_>>();
            let [name, sha, "commit", ""] = fields.as_slice() else {
                return Err(unavailable());
            };
            branches.push(GitBranch {
                name: name
                    .strip_prefix("refs/heads/")
                    .ok_or_else(unavailable)?
                    .to_owned(),
                head: oid(sha)?,
            });
        }
        Ok(branches)
    }
}

fn invalid_branch() -> Error {
    Error::invalid("Choose a valid local branch name")
}

impl Review {
    fn branch_exists(&self, name: &str) -> Result<bool> {
        if name.is_empty()
            || name.len() > 240
            || name.starts_with('-')
            || name == "HEAD"
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_./".contains(c))
        {
            return Err(invalid_branch());
        }
        checked(
            self.checkout
                .command()
                .args(["check-ref-format", "--branch", name]),
            self.checkout.deadline,
        )
        .map_err(|_| invalid_branch())?;
        Ok(self.branches.iter().any(|branch| branch.name == name))
    }

    pub(super) fn create_branch(&self, name: &str) -> Result<()> {
        if self.branch_exists(name)? {
            return Err(Error::conflict("branch_exists", "Branch already exists"));
        }
        let head =
            self.status.head.as_deref().ok_or_else(|| {
                Error::conflict("unborn_branch", "Create the initial commit first")
            })?;
        let reference = format!("refs/heads/{name}");
        checked(
            self.checkout.command().args([
                "update-ref",
                "--no-deref",
                &reference,
                head,
                &"0".repeat(head.len()),
            ]),
            self.checkout.deadline,
        )?;
        Ok(())
    }

    pub(super) fn switch_branch(&self, name: &str) -> Result<()> {
        if !self.branch_exists(name)? {
            return Err(invalid_branch());
        }
        if self.dirty {
            return Err(Error::conflict(
                "dirty_checkout",
                "Switch branches only from a clean checkout",
            ));
        }
        checked(
            self.checkout.command().args([
                "switch",
                "--quiet",
                "--no-guess",
                "--no-recurse-submodules",
                "--no-overwrite-ignore",
                "--",
                name,
            ]),
            self.checkout.deadline,
        )
        .map_err(|_| {
            Error::conflict(
                "switch_failed",
                "Git could not switch without overwriting files or another worktree",
            )
        })?;
        Ok(())
    }
}
