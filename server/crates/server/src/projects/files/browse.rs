//! Bounded listing, reading and literal search over the same visible tree.
use super::{
    Checkout, MAX_ENTRIES, MAX_SEARCH, MAX_TEXT,
    access::{Target, ensure_named, entry, io, snapshot, visible, within_bounds},
};
use crate::Result;
use lil_code_protocol::{EntryKind, FileEntry, FileList, FileMatch, FileMatches, FileText};
use rustix::fs::{Dir, FileType};

impl Checkout {
    pub(super) fn read(&self, path: &str, max: usize) -> Result<FileText> {
        let target = Target::parse(path)?;
        let (dir, file) = target.open(self)?;
        let snapshot = snapshot(&file, path, max)?;
        ensure_named(&dir, target.name, &file)?;
        self.verify(target.folder, &dir)?;
        Ok(snapshot)
    }

    pub(super) fn list(&self, path: &str, remaining: &mut usize) -> Result<FileList> {
        let dir = self.directory(path)?;
        let mut list = FileList {
            entries: Vec::new(),
            truncated: false,
        };
        for item in Dir::read_from(&dir).map_err(io)? {
            let item = item.map_err(io)?;
            let raw = item.file_name();
            if matches!(raw.to_bytes(), b"." | b"..") {
                continue;
            }
            if *remaining == 0 {
                list.truncated = true;
                break;
            }
            *remaining -= 1;
            let Ok(name) = raw.to_str() else { continue };
            if !visible(name) {
                continue;
            }
            let relative = if path.is_empty() {
                name.to_owned()
            } else {
                format!("{path}/{name}")
            };
            if !within_bounds(&relative) {
                list.truncated = true;
                continue;
            }
            let Ok(stat) = entry(&dir, name) else {
                continue;
            };
            let (kind, size) = if FileType::from_raw_mode(stat.st_mode) == FileType::Directory {
                (EntryKind::Directory, None)
            } else {
                (EntryKind::File, Some(stat.st_size as u64))
            };
            list.entries.push(FileEntry {
                path: relative,
                kind,
                size,
            });
        }
        self.verify(path, &dir)?;
        list.entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(list)
    }

    pub(super) fn search(&self, path: String, query: &str, limit: usize) -> Result<FileMatches> {
        let mut result = FileMatches {
            matches: Vec::new(),
            truncated: false,
        };
        let mut dirs = vec![path];
        let mut remaining = MAX_ENTRIES;
        let mut budget = MAX_SEARCH;
        while let Some(dir) = dirs.pop() {
            let list = self.list(&dir, &mut remaining)?;
            result.truncated |= list.truncated;
            for entry in list.entries {
                let Some(size) = entry.size else {
                    dirs.push(entry.path);
                    continue;
                };
                if size > MAX_TEXT as u64 {
                    result.truncated = true;
                    continue;
                }
                if size > budget as u64 {
                    result.truncated = true;
                    return Ok(result);
                }
                // Charge the full read even for invalid text, and cap each
                // actual read at that amount if the file grows concurrently.
                budget -= size as usize;
                let Ok(file) = self.read(&entry.path, size as usize) else {
                    continue;
                };
                for (line_number, line) in file.text.lines().enumerate() {
                    let Some(start) = line.find(query) else {
                        continue;
                    };
                    if result.matches.len() == limit {
                        result.truncated = true;
                        return Ok(result);
                    }
                    let prefix = &line[..start];
                    let left = prefix.char_indices().rev().nth(63).map_or(0, |(i, _)| i);
                    let end = start + query.len();
                    let right = end
                        + line[end..]
                            .char_indices()
                            .nth(96)
                            .map_or(line.len() - end, |(i, _)| i);
                    result.matches.push(FileMatch {
                        path: entry.path.clone(),
                        line: line_number + 1,
                        column: prefix.chars().count() + 1,
                        preview: line[left..right].into(),
                    });
                }
            }
            if remaining == 0 && !dirs.is_empty() {
                result.truncated = true;
                break;
            }
        }
        Ok(result)
    }
}
