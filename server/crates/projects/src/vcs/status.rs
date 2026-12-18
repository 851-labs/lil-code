//! Turn Git porcelain into a checkout review and a state token. Never
//! expose protected names, even when they make the checkout dirty.
use super::{CONTENT_LIMIT, GitCheckout, Review, repository::valid_path};
use crate::{
    Result,
    git::{checked, unavailable},
    identity,
    protection::{Checked, Contents},
};
use lil_code_protocol::{GitBranches, GitFile, GitStatus};
use std::{collections::BTreeMap, time::Instant};

struct StatusRows {
    files: Vec<GitFile>,
    working: BTreeMap<String, blake3::Hash>,
    blocked: bool,
    protected_index: bool,
}

impl GitCheckout {
    pub(super) fn review<'a>(
        self,
        project: &'a str,
        thread: Option<&'a str>,
    ) -> Result<Review<'a>> {
        let refs = self.branches()?;
        let blocked = self.operation_in_progress()?;
        let raw = self.raw_status()?;
        let mut hash = self.state_hash(project, thread, &refs, &raw)?;
        let rows = self.read_files(&raw, blocked, &mut hash)?;

        // Even a protected deletion can carry old text. Withhold the whole
        // staged patch until the operator resolves the index locally.
        let blocked = rows.blocked || rows.protected_index;
        let (staged_patch, truncated) = if rows.protected_index {
            (String::new(), true)
        } else {
            self.staged(refs.head.as_deref(), None)?
        };
        feed(&mut hash, staged_patch.as_bytes());
        feed(&mut hash, &[truncated.into(), blocked.into()]);
        let state = hash.finalize().to_hex().to_string();

        Ok(Review {
            project,
            thread,
            checkout: self,
            branches: refs.branches,
            dirty: !raw.is_empty(),
            working: rows.working,
            status: GitStatus {
                state,
                head: refs.head,
                branch: refs.branch,
                files: rows.files,
                staged_patch,
                truncated,
                blocked,
            },
        })
    }

    fn raw_status(&self) -> Result<Vec<u8>> {
        checked(
            self.command().args([
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=all",
                "--no-renames",
                "--ignore-submodules=dirty",
                "--",
            ]),
            self.deadline,
        )
    }

    // Preserve the field order and length framing of outstanding review
    // tokens. Working file digests follow in Git's original record order.
    fn state_hash(
        &self,
        project: &str,
        thread: Option<&str>,
        refs: &GitBranches,
        raw: &[u8],
    ) -> Result<blake3::Hasher> {
        let mut hash = blake3::Hasher::new();
        let context = serde_json::to_vec(&(
            project,
            thread,
            &self.root.path,
            identity(&self.root.path)?,
            identity(&self.admin)?,
            &refs.head,
            &refs.branch,
            &refs.branches,
        ))?;
        feed(&mut hash, &context);
        feed(&mut hash, raw);
        Ok(hash)
    }

    fn read_files(
        &self,
        raw: &[u8],
        mut blocked: bool,
        hash: &mut blake3::Hasher,
    ) -> Result<StatusRows> {
        let mut budget = CONTENT_LIMIT;
        let mut protected_index = false;
        let mut working = BTreeMap::new();
        let mut files = BTreeMap::<String, GitFile>::new();
        for (number, row) in std::str::from_utf8(raw)
            .map_err(|_| unavailable())?
            .split_terminator('\0')
            .enumerate()
        {
            let (file, unsupported) = status_entry(row)?;
            blocked |= unsupported;
            if number >= 4096 || Instant::now() >= self.deadline {
                return Err(unavailable());
            }
            let Ok(entry) = Checked::new(&self.root.path, &file.path) else {
                protected_index |= file.index.is_some();
                continue;
            };
            if !blocked && file.worktree.is_some() {
                if entry.length() > budget {
                    blocked = true;
                } else {
                    let digest = working_hash(entry.read(budget)?.as_ref());
                    budget -= entry.length();
                    feed(hash, digest.as_bytes());
                    working.insert(file.path.clone(), digest);
                }
            }
            insert_file(&mut files, file)?;
        }
        Ok(StatusRows {
            files: files.into_values().collect(),
            working,
            blocked,
            protected_index,
        })
    }
}

fn insert_file(files: &mut BTreeMap<String, GitFile>, file: GitFile) -> Result<()> {
    // Git emits two records for a staged deletion with an untracked
    // replacement. Preserve both actions under a single literal path.
    if let Some(previous) = files.get_mut(&file.path) {
        if previous.index.as_deref() != Some("D") || file.worktree.as_deref() != Some("?") {
            return Err(unavailable());
        }
        previous.worktree = file.worktree;
    } else {
        files.insert(file.path.clone(), file);
    }
    Ok(())
}

fn status_entry(row: &str) -> Result<(GitFile, bool)> {
    let (xy, path, blocked) = if let Some(path) = row.strip_prefix("? ") {
        (".?", path.trim_end_matches('/'), path.ends_with('/'))
    } else {
        // Porcelain v2 has nine fields for an ordinary path and eleven
        // for an unmerged path. Split only the fixed fields because the
        // final path may contain spaces or newlines.
        let count = match row.as_bytes().first() {
            Some(b'1') => 9,
            Some(b'u') => 11,
            _ => return Err(unavailable()),
        };
        let mut parts = row.splitn(count, ' ');
        let xy = parts.nth(1).ok_or_else(unavailable)?;
        let sub = parts.next().ok_or_else(unavailable)?;
        (
            xy,
            parts.nth(count - 4).ok_or_else(unavailable)?,
            count == 11 || sub != "N...",
        )
    };
    let [index, worktree] = xy.as_bytes() else {
        return Err(unavailable());
    };
    if !valid_path(path) || !xy.is_ascii() {
        return Err(unavailable());
    }
    let letter = |code: u8| (code != b'.').then(|| char::from(code).to_string());
    Ok((
        GitFile {
            path: path.to_owned(),
            index: letter(*index),
            worktree: letter(*worktree),
        },
        blocked,
    ))
}

fn feed(hash: &mut blake3::Hasher, bytes: &[u8]) {
    hash.update(&(bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

// Retain a digest, never a second copy of all checkout bytes.
pub(super) fn working_hash(content: Option<&Contents>) -> blake3::Hash {
    let mut hash = blake3::Hasher::new();
    if let Some(data) = content {
        feed(&mut hash, data.mode.as_bytes());
        feed(&mut hash, &data.bytes);
    }
    hash.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_keeps_literal_whitespace_in_the_final_field() -> Result<()> {
        let row = "1 MM N... 100644 100644 100644 a b with spaces\nand lines";
        let (file, blocked) = status_entry(row)?;
        assert!(!blocked);
        assert_eq!(file.index.as_deref(), Some("M"));
        assert_eq!(file.worktree.as_deref(), Some("M"));
        assert_eq!(file.path, "with spaces\nand lines");
        Ok(())
    }

    #[test]
    fn unsupported_paths_and_conflicts_always_block_a_write() -> Result<()> {
        for row in [
            "u UU N... 100644 100644 100644 100644 a b c conflict",
            "1 .M S.M. 160000 160000 160000 a b submodule",
            "? nested/",
        ] {
            let (_, blocked) = status_entry(row)?;
            assert!(blocked);
        }
        for row in [
            "? ../outside",
            "? .git/config",
            "1 M. N... missing",
            "2 R. rename",
        ] {
            assert!(status_entry(row).is_err());
        }
        Ok(())
    }

    #[test]
    fn only_staged_deletions_accept_an_untracked_replacement() -> Result<()> {
        let mut files = BTreeMap::new();
        let (tracked, _) = status_entry("1 M. N... 100644 100644 100644 a b file")?;
        let (replacement, _) = status_entry("? file")?;
        insert_file(&mut files, tracked)?;
        assert!(insert_file(&mut files, replacement).is_err());
        Ok(())
    }
}
