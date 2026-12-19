//! Collect test inputs through the same descriptors used by file.read.
//! The destination is a fresh private tree. The command never runs here
//! until collection has finished and the owner has approved the preview.
use super::{
    Checkout, MAX_TEXT,
    access::{Target, bytes, ensure_named, io},
};
use crate::{Error, Result};
use lil_code_protocol::EntryKind;
use serde::Serialize;
use std::{
    fs::{DirBuilder, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::Path,
};

const SOURCE_BYTES: usize = 32 * 1024 * 1024;
const DEPENDENCY_BYTES: usize = 16 * 1024 * 1024;
const DEPENDENCY_FILE: usize = 2 * 1024 * 1024;
const ENTRIES: usize = 8192;

/// Counts included in the command result for the prepared copy.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSources {
    /// All copied regular files, including dependencies and images.
    pub files: usize,
    /// Total size of those files.
    pub bytes: usize,
    /// Visible JavaScript modules and package manifests in node_modules.
    pub dependency_files: usize,
    /// Additional visible entries skipped after the file API exclusions.
    pub omitted_entries: usize,
}

impl Checkout {
    /// Create a bounded working copy for an isolated command. The caller
    /// supplies a new child of a private temporary directory and removes it
    /// on any error. No path from the checkout is used as a link target.
    pub fn copy_command_sources(&self, destination: &Path) -> Result<CommandSources> {
        let mut summary = CommandSources::default();
        let mut dependencies = Vec::new();
        let mut pending = vec![String::new()];
        let mut entries = ENTRIES;
        let mut budget = SOURCE_BYTES;
        directory(destination)?;
        while let Some(path) = pending.pop() {
            let list = self.list(&path, &mut entries)?;
            if list.truncated {
                return Err(Error::Invalid("Project exceeds the test copy limit"));
            }
            for entry in list.entries {
                let name = &entry.path;
                let target = destination.join(name);
                if entry.kind == EntryKind::Directory {
                    match name.rsplit('/').next() {
                        Some("target" | "__pycache__") => summary.omitted_entries += 1,
                        Some("node_modules") => dependencies.push(entry.path),
                        _ => {
                            directory(&target)?;
                            pending.push(entry.path);
                        }
                    }
                    continue;
                }
                let size = entry.size.ok_or(Error::FileUnavailable)?;
                if size > MAX_TEXT as u64 {
                    summary.omitted_entries += 1;
                    continue;
                }
                // Charge even rejected binary input and never allow a later
                // growth to exceed the number of bytes we reserved.
                budget = budget
                    .checked_sub(size as usize)
                    .ok_or(Error::Invalid("Project exceeds the test copy limit"))?;
                match self.command_file(name, size as usize)? {
                    Some(source) => source.save(&target, &mut summary)?,
                    None => summary.omitted_entries += 1,
                }
            }
        }
        self.copy_modules(destination, dependencies, &mut summary)?;
        self.verify_root()?;
        Ok(summary)
    }

    // The dependency budget is separate. An oversized installation must not
    // make ordinary project commands impossible or leave a half-copied tree.
    fn copy_modules(
        &self,
        destination: &Path,
        mut pending: Vec<String>,
        summary: &mut CommandSources,
    ) -> Result<()> {
        let roots = pending.len();
        let mut entries = ENTRIES;
        let mut budget = DEPENDENCY_BYTES;
        let mut dirs = vec![];
        let mut modules = vec![];
        let mut skipped = 0;
        while let Some(path) = pending.pop() {
            let list = self.list(&path, &mut entries)?;
            if list.truncated {
                summary.omitted_entries += roots;
                return Ok(());
            }
            dirs.push(path);
            for entry in list.entries {
                if entry.kind == EntryKind::Directory {
                    pending.push(entry.path);
                    continue;
                }
                if !matches!(
                    entry.path.rsplit_once('.'),
                    Some((_, "js" | "mjs" | "cjs" | "json"))
                ) {
                    skipped += 1;
                    continue;
                }
                let size = entry.size.ok_or(Error::FileUnavailable)?;
                if size > DEPENDENCY_FILE as u64 {
                    skipped += 1;
                    continue;
                }
                let Some(left) = budget.checked_sub(size as usize) else {
                    summary.omitted_entries += roots;
                    return Ok(());
                };
                budget = left;
                match self.command_file(&entry.path, size as usize)? {
                    Some(source) => modules.push((entry.path, source)),
                    None => skipped += 1,
                }
            }
        }
        for dir in dirs {
            directory(&destination.join(dir))?;
        }
        summary.omitted_entries += skipped;
        summary.dependency_files = modules.len();
        for (path, source) in modules {
            source.save(&destination.join(path), summary)?;
        }
        Ok(())
    }

    fn command_file(&self, path: &str, limit: usize) -> Result<Option<Source>> {
        let target = Target::parse(path)?;
        let (dir, file) = target.open(self)?;
        let (meta, data) = bytes(&file, limit).map_err(|e| match e {
            Error::Invalid(_) => Error::FileChanged,
            other => other,
        })?;
        if data.len() != limit {
            return Err(Error::FileChanged);
        }
        ensure_named(&dir, target.name, &file)?;
        self.verify(target.folder, &dir)?;
        let text = !data.contains(&0) && std::str::from_utf8(&data).is_ok();
        if !text && !image(path, &data) {
            return Ok(None);
        }
        Ok(Some(Source {
            data,
            executable: text && meta.mode() & 0o100 != 0,
        }))
    }
}

fn image(path: &str, data: &[u8]) -> bool {
    match path.rsplit_once('.') {
        Some((_, "png")) => data.starts_with(b"\x89PNG\r\n\x1a\n"),
        Some((_, "jpg" | "jpeg")) => data.starts_with(&[0xff, 0xd8, 0xff]),
        Some((_, "gif")) => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        Some((_, "webp")) => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

struct Source {
    data: Vec<u8>,
    executable: bool,
}

fn directory(path: &Path) -> Result<()> {
    DirBuilder::new().mode(0o700).create(path).map_err(io)
}

impl Source {
    fn save(&self, target: &Path, summary: &mut CommandSources) -> Result<()> {
        let mut output = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(if self.executable { 0o700 } else { 0o600 })
            .open(target)
            .map_err(io)?;
        output.write_all(&self.data).map_err(io)?;
        summary.files += 1;
        summary.bytes += self.data.len();
        Ok(())
    }
}
