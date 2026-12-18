//! Render bounded unified diffs. A file already dirty before the turn has
//! a different comparison base and must never fall back to a HEAD diff.
use super::{
    Changes, Output, diff,
    review::{ChangeKind, ChangedPaths, Fingerprint, MAX_FILES, MAX_PATCH, MAX_REVIEW},
    run, run_with_input, unavailable,
};
use crate::{Result, protection::Checked};
use lil_code_protocol::FileChange;
use std::{
    collections::BTreeMap,
    path::{Component, Path},
    time::Instant,
};

const MAX_INPUT: u64 = 8 * 1024 * 1024;

pub(super) fn render(
    root: &Path,
    head: Option<&str>,
    paths: ChangedPaths,
    dirty: &BTreeMap<String, Fingerprint>,
    deadline: Instant,
) -> Result<Changes> {
    let mut files: Vec<FileChange> = vec![];
    let mut preexisting = vec![];
    let mut budget = MAX_REVIEW - 32; // both arrays and their field names
    for (path, kind) in paths {
        if files.len() >= MAX_FILES || budget < 1024 || Instant::now() >= deadline {
            if let Some(last) = files.last_mut() {
                last.truncated = true;
            }
            break;
        }

        let previous = dirty.get(&path);
        let checked = Checked::new(root, &path)?;
        let (patch, truncated) = match previous {
            Some(old) => relative_patch(root, &path, old, kind, budget, deadline)?,
            None if kind == ChangeKind::Replaced => {
                replacement_patch(root, &path, head, budget, deadline)?
            }
            None => head_patch(root, &path, head, kind, budget, deadline)?,
        };
        checked.recheck()?;

        let mut change = FileChange {
            path,
            status: kind.status().into(),
            patch,
            truncated,
        };
        let size = fit_patch(&mut change, previous.is_some(), budget)?;
        if size > budget {
            if let Some(last) = files.last_mut() {
                last.truncated = true;
            }
            break;
        }
        budget -= size;
        if previous.is_some() {
            preexisting.push(change.path.clone());
        }
        files.push(change);
    }
    Ok(Changes {
        files,
        omitted: false,
        checkpoint: None,
        preexisting,
    })
}

// JSON escaping can make a short patch much larger on the wire. Include
// the repeated path in the preexisting list and both separator bytes.
fn fit_patch(change: &mut FileChange, preexisting: bool, budget: usize) -> Result<usize> {
    let overhead = if preexisting {
        serde_json::to_vec(&change.path)?.len() + 2
    } else {
        1
    };
    loop {
        let size = serde_json::to_vec(change)?.len() + overhead;
        if size <= budget || change.patch.is_empty() {
            return Ok(size);
        }
        change
            .patch
            .truncate(change.patch.floor_char_boundary(change.patch.len() / 2));
        change.truncated = true;
    }
}

// A no-index diff interprets a bare "-" as stdin.
fn literal_path(path: &str) -> &str {
    if path == "-" { "./-" } else { path }
}

fn replacement_patch(
    root: &Path,
    path: &str,
    head: Option<&str>,
    budget: usize,
    deadline: Instant,
) -> Result<(String, bool)> {
    let limit = budget.min(MAX_PATCH);
    let (mut text, truncated) = head_patch(root, path, head, ChangeKind::Deleted, limit, deadline)?;
    if truncated {
        return Ok((text, true));
    }
    let (added, cut) = head_patch(
        root,
        path,
        None,
        ChangeKind::Untracked,
        limit - text.len(),
        deadline,
    )?;
    text.push_str(&added);
    Ok((text, cut))
}

fn head_patch(
    root: &Path,
    path: &str,
    head: Option<&str>,
    kind: ChangeKind,
    budget: usize,
    deadline: Instant,
) -> Result<(String, bool)> {
    let rel = Path::new(path);
    if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
        return Err(unavailable());
    }
    let full = root.join(rel);
    if kind != ChangeKind::Deleted {
        // Do not let no-index descend into nested checkouts, follow a
        // symlinked directory or open a special file. Git reads a final
        // symlink as its link text, never as the contents of its target.
        let parent = full.parent().ok_or_else(unavailable)?;
        if parent.canonicalize().ok().as_deref() != Some(parent) {
            return Ok((String::new(), true));
        }
        let Ok(meta) = full.symlink_metadata() else {
            return Ok((String::new(), true));
        };
        if !(meta.is_symlink() || meta.is_file()) || meta.len() > MAX_INPUT {
            return Ok((String::new(), true));
        }
    }
    let no_index = kind == ChangeKind::Untracked || head.is_none();
    let mut cmd = diff(root, no_index);
    if no_index {
        cmd.args(["--", "/dev/null", literal_path(path)]);
    } else {
        cmd.args([head.ok_or_else(unavailable)?, "--", path]);
    }
    let limit = MAX_PATCH.min(budget);
    let Output {
        status,
        bytes,
        truncated,
    } = run(&mut cmd, limit, deadline)?;
    if !truncated && !(status.success() || no_index && status.code() == Some(1)) {
        return Err(unavailable());
    }
    let raw = &bytes[..limit.min(bytes.len())];
    match std::str::from_utf8(raw) {
        Ok(s) => Ok((s.to_owned(), truncated)),
        Err(e) => Ok((
            String::from_utf8_lossy(&raw[..e.valid_up_to()]).into_owned(),
            true,
        )),
    }
}

// Produce only the hunks between the pre-turn bytes and the current
// file. Git reads the old bytes from stdin. Neither staging nor a temp file
// is needed. Never fall back to an unrelated HEAD-relative patch.
fn relative_patch(
    root: &Path,
    path: &str,
    old: &Fingerprint,
    kind: ChangeKind,
    budget: usize,
    deadline: Instant,
) -> Result<(String, bool)> {
    let Fingerprint::Content(bytes, _) = old else {
        return Ok((String::new(), true));
    };
    if kind != ChangeKind::Modified || path.chars().any(char::is_control) || bytes.contains(&0) {
        return Ok((String::new(), true));
    }
    let full = root.join(path);
    if !full
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_INPUT)
    {
        return Ok((String::new(), true));
    }
    let limit = MAX_PATCH.min(budget);
    let mut cmd = diff(root, true);
    cmd.args([
        "--unified=0",
        "--inter-hunk-context=0",
        "--",
        "-",
        literal_path(path),
    ]);
    let out = run_with_input(&mut cmd, limit, deadline, Some(bytes))?;
    if !out.truncated && out.status.code() != Some(1) {
        return Ok((String::new(), true));
    }
    // Replace the stdin pseudo-path with the actual filename. Git alone
    // computes hunks, including line numbers and missing-final-newline marks.
    let Ok(raw) = std::str::from_utf8(&out.bytes) else {
        return Ok((String::new(), true));
    };
    let Some((_, hunks)) = raw.split_once("\n@@ ") else {
        return Ok((String::new(), true));
    };
    // Even -U0 can copy an earlier line into a hunk's optional
    // function heading. Keep only the line ranges in each heading.
    let mut patch = format!("--- a/{path}\n+++ b/{path}\n");
    for line in format!("@@ {hunks}").split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("@@ ") {
            let Some((range, _)) = rest.split_once(" @@") else {
                return Ok((String::new(), true));
            };
            patch.push_str("@@ ");
            patch.push_str(range);
            patch.push_str(" @@\n");
        } else {
            patch.push_str(line);
        }
    }
    let truncated = out.truncated || patch.len() > limit;
    patch.truncate(patch.floor_char_boundary(limit.min(patch.len())));
    Ok((patch, truncated))
}
