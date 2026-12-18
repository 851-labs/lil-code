//! Read the complete staged patch and update only explicitly selected paths.
use super::{
    CONTENT_LIMIT, GitCheckout, Review,
    repository::{output_oid, valid_path},
    stale,
    status::working_hash,
};
use crate::{
    Error, Result,
    git::{self, checked, unavailable},
    protection::{Checked, Contents},
};
use std::{collections::BTreeSet, time::Instant};

const PATCH_LIMIT: usize = 512 * 1024;

enum Source {
    Worktree,
    Index,
}

impl GitCheckout {
    pub(super) fn staged(&self, head: Option<&str>, tree: Option<&str>) -> Result<(String, bool)> {
        let mut diff = git::diff(&self.root.path, false);
        diff.args([
            "--raw",
            "-z",
            "--patch",
            "--binary",
            "--full-index",
            "--submodule=short",
            "--ignore-submodules=none",
            "--no-relative",
            "-O/dev/null",
        ]);
        if tree.is_none() {
            diff.arg("--cached");
        }
        if let Some(head) = head {
            diff.arg(head);
        }
        if let Some(tree) = tree {
            diff.arg(tree);
        }
        let output = git::run(diff.arg("--"), PATCH_LIMIT * 2, self.deadline)?;
        if !output.truncated && !output.status.success() {
            return Err(unavailable());
        }
        if output.bytes.is_empty() {
            return Ok((String::new(), false));
        }
        // Check the NUL-delimited paths emitted by the *same* diff that provides
        // the patch. This also protects against an index swap after git.status.
        let Some(split) = output.bytes.windows(2).position(|s| s == [0, 0]) else {
            return Err(unavailable());
        };
        self.validate_diff_paths(&output.bytes[..split])?;
        let patch = &output.bytes[split + 2..];
        let bytes = &patch[..patch.len().min(PATCH_LIMIT)];
        let end = std::str::from_utf8(bytes).map_or_else(|e| e.valid_up_to(), str::len);
        Ok((
            String::from_utf8_lossy(&bytes[..end]).into_owned(),
            output.truncated || end != patch.len(),
        ))
    }

    fn validate_diff_paths(&self, raw: &[u8]) -> Result<()> {
        let mut fields = raw.split(|b| *b == 0);
        while let Some(header) = fields.next() {
            if !header.starts_with(b":") || Instant::now() >= self.deadline {
                return Err(unavailable());
            }
            let path = std::str::from_utf8(fields.next().ok_or_else(unavailable)?)
                .map_err(|_| unavailable())?;
            Checked::new(&self.root.path, path)?;
        }
        Ok(())
    }
}

impl Review {
    fn validate_selection(&self, paths: &[String], source: Source) -> Result<()> {
        let invalid_path = || Error::Invalid("Select exact changed files from git.status");
        let mut selected = BTreeSet::new();
        if !(1..=128).contains(&paths.len())
            || paths.iter().map(String::len).sum::<usize>() > 64 * 1024
        {
            return Err(Error::Invalid("Select 1 to 128 paths within 64 KiB"));
        }
        for path in paths {
            if !valid_path(path) || !selected.insert(path) {
                return Err(invalid_path());
            }
            let eligible = self.status.files.iter().any(|file| {
                file.path == *path
                    && match source {
                        Source::Worktree => file.worktree.is_some(),
                        Source::Index => file.index.is_some(),
                    }
            });
            if !eligible || Checked::new(&self.checkout.root.path, path).is_err() {
                return Err(invalid_path());
            }
        }
        Ok(())
    }

    pub(super) fn unstage(self, paths: &[String]) -> Result<()> {
        self.checkout.verify_write()?;
        self.validate_selection(paths, Source::Index)?;
        let mut cmd = self.checkout.command();
        if let Some(head) = &self.status.head {
            cmd.args(["restore", "--staged", &format!("--source={head}"), "--"]);
        } else {
            cmd.args(["update-index", "--force-remove", "--"]);
        }
        checked(cmd.args(paths), self.checkout.deadline)?;
        Ok(())
    }

    // Passing names to git add would reopen them and could recursively stage
    // unreviewed files if a selected path were replaced by a directory.
    pub(super) fn stage(self, paths: &[String]) -> Result<()> {
        self.checkout.verify_write()?;
        self.validate_selection(paths, Source::Worktree)?;
        let mut index = String::new();
        let mut entries = Vec::new();
        let mut budget = CONTENT_LIMIT;
        for path in paths {
            let entry = Checked::new(&self.checkout.root.path, path)?;
            let content = entry.read(budget)?;
            budget -= entry.length();
            if self.working.get(path) != Some(&working_hash(content.as_ref())) {
                return Err(stale());
            }
            let (mode, oid) = match content {
                Some(content) => (content.mode, self.write_blob(path, &content)?),
                None => ("0", self.deletion_oid()?),
            };
            index.push_str(&format!("{mode} {oid}\t{path}\0"));
            entries.push(entry);
        }

        // Recheck every descriptor immediately before the single index update.
        for entry in entries {
            entry.recheck()?;
        }
        self.checkout.checked_input(
            self.checkout
                .command()
                .args(["update-index", "-z", "--index-info"]),
            index.as_bytes(),
        )?;
        Ok(())
    }

    fn write_blob(&self, path: &str, content: &Contents) -> Result<String> {
        let mut cmd = self.checkout.command();
        cmd.args(["hash-object", "-w", "--stdin"]);
        if content.mode != "120000" {
            // Preserve built-in Git attribute and EOL conversions for files.
            cmd.arg(format!("--path={path}"));
        }
        output_oid(&self.checkout.checked_input(&mut cmd, &content.bytes)?)
    }

    fn deletion_oid(&self) -> Result<String> {
        // Before the first commit, probe this repository's object ID width.
        let width = match &self.status.head {
            Some(head) => head.len(),
            None => output_oid(&checked(
                self.checkout.command().args(["hash-object", "--stdin"]),
                self.checkout.deadline,
            )?)?
            .len(),
        };
        Ok("0".repeat(width))
    }
}
