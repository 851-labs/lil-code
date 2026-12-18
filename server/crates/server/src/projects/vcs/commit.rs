//! Commit exactly the reviewed tree via local Git plumbing. Never run a
//! commit editor, a signer or an implicit stage.
use super::{Review, repository::output_oid, stale};
use crate::{Error, Result, projects::git::checked};
use lil_code_protocol::{GitCommit, GitCommitted};
use std::process::Command;

impl Review {
    pub(super) fn commit(&self, p: &GitCommit) -> Result<GitCommitted> {
        if self.status.truncated || self.status.staged_patch.is_empty() {
            return Err(Error::conflict(
                "review_required",
                "Review a complete, nonempty staged patch first",
            ));
        }
        validate(p)?;
        let tree = self.reviewed_tree()?;
        let commit = self.create_commit(p, &tree)?;
        self.advance_ref(p, &commit)?;
        Ok(GitCommitted { commit })
    }

    // Seal the tree before creating the commit. Even an index replacement
    // between inspection and write-tree must not add an unreviewed change.
    fn reviewed_tree(&self) -> Result<String> {
        let tree = output_oid(&checked(
            self.checkout.command().arg("write-tree"),
            self.checkout.deadline,
        )?)?;
        let base = match &self.status.head {
            Some(head) => head.clone(),
            None => output_oid(&checked(
                self.checkout.command().arg("mktree"),
                self.checkout.deadline,
            )?)?,
        };
        let (patch, truncated) = self.checkout.staged(Some(&base), Some(&tree))?;
        if truncated || patch != self.status.staged_patch {
            return Err(stale());
        }
        Ok(tree)
    }

    fn unsigned_command(&self, p: &GitCommit) -> Command {
        let mut cmd = self.checkout.command();
        cmd.env("GIT_AUTHOR_NAME", &p.author_name)
            .env("GIT_AUTHOR_EMAIL", &p.author_email)
            .env("GIT_COMMITTER_NAME", &p.author_name)
            .env("GIT_COMMITTER_EMAIL", &p.author_email);
        cmd
    }

    fn create_commit(&self, p: &GitCommit, tree: &str) -> Result<String> {
        let mut cmd = self.unsigned_command(p);
        cmd.args(["commit-tree", "--no-gpg-sign", tree]);
        if let Some(parent) = &self.status.head {
            cmd.args(["-p", parent]);
        }
        // Keep the message out of argv and never invoke an editor or a signer.
        let mut message = p.message.clone();
        if !message.ends_with('\n') {
            message.push('\n');
        }
        let output = self
            .checkout
            .checked_input(cmd.args(["-F", "-"]), message.as_bytes())?;
        output_oid(&output)
    }

    // Update only the reviewed ref and compare its old value atomically.
    fn advance_ref(&self, p: &GitCommit, commit: &str) -> Result<()> {
        let reference = self
            .status
            .branch
            .as_ref()
            .map_or_else(|| "HEAD".to_owned(), |name| format!("refs/heads/{name}"));
        let expected = match &self.status.head {
            Some(head) => head.clone(),
            None => "0".repeat(commit.len()),
        };
        checked(
            self.unsigned_command(p).args([
                "update-ref",
                "--no-deref",
                "-m",
                "Lil Code commit",
                &reference,
                commit,
                &expected,
            ]),
            self.checkout.deadline,
        )
        .map_err(|_| stale())?;
        Ok(())
    }
}

fn validate(p: &GitCommit) -> Result<()> {
    let identity = |s: &str| {
        !s.is_empty()
            && s.len() <= 254
            && s.trim() == s
            && !s.contains(['<', '>'])
            && !s.chars().any(char::is_control)
    };
    let email = &p.author_email;
    let valid_email = identity(email)
        && email.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty() && !domain.is_empty() && !domain.contains('@')
        })
        && !email.chars().any(char::is_whitespace);
    let valid_message =
        !p.message.trim().is_empty() && p.message.len() <= 16 * 1024 && !p.message.contains('\0');
    if !identity(&p.author_name) || !valid_email || !valid_message {
        return Err(Error::invalid(
            "Provide a name, email and nonempty commit message within 16 KiB",
        ));
    }
    Ok(())
}
