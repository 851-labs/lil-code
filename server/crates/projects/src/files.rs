//! Keep all name, descriptor, byte and version checks behind the same API.
mod access;
mod browse;
mod command;
mod save;

use crate::{Checkout, Error, Result};
use access::directory_path;
pub use command::CommandSources;
use miso_protocol::{FileList, FileMatches, FileSaved, FileState, FileText};

const MAX_TEXT: usize = 256 * 1024;
const MAX_SEARCH: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;

fn limit(value: Option<usize>, default: usize, max: usize) -> Result<usize> {
    let limit = value.unwrap_or(default);
    if !(1..=max).contains(&limit) {
        return Err(Error::Invalid("Limit outside the supported range"));
    }
    Ok(limit)
}

impl Checkout {
    /// Only report paths that pass the checkout's name and link checks.
    /// A missing leaf can be the target of a creation.
    pub fn visible_path(&self, path: &str, directory: bool) -> bool {
        if directory && path.is_empty() {
            return true;
        }
        let Ok(target) = access::Target::parse(path) else {
            return false;
        };
        let Ok(parent) = self.directory(target.folder) else {
            return false;
        };
        match access::entry(&parent, target.name) {
            Ok(_) | Err(Error::Missing) => true,
            Err(_) => false,
        }
    }

    /// List one visible directory. Only an omitted path selects the root.
    pub fn list_files(&self, path: Option<String>, count: Option<usize>) -> Result<FileList> {
        let path = directory_path(path)?;
        let limit = limit(count, 200, 500)?;
        let mut remaining = MAX_ENTRIES;
        let mut list = self.list(&path, &mut remaining)?;
        list.truncated |= list.entries.len() > limit;
        list.entries.truncate(limit);
        Ok(list)
    }

    /// Read bounded UTF-8 text and a revision covering the path and file.
    pub fn read_file(&self, path: &str) -> Result<FileText> {
        self.read(path, MAX_TEXT)
    }

    /// Compare a previously observed revision with the current file or absence.
    pub fn watch_file(&self, path: String, previous: Option<String>) -> Result<FileState> {
        let version = match self.read_file(&path) {
            Ok(file) => Some(file.version),
            Err(Error::Missing) => None,
            Err(e) => return Err(e),
        };
        Ok(FileState {
            path,
            exists: version.is_some(),
            changed: version != previous,
            version,
        })
    }

    /// Search visible UTF-8 files for a literal, single-line query.
    pub fn search_files(
        &self,
        path: Option<String>,
        query: &str,
        count: Option<usize>,
    ) -> Result<FileMatches> {
        if query.trim().is_empty() || query.len() > 256 || query.contains(['\r', '\n', '\0']) {
            return Err(Error::Invalid(
                "Choose a single-line query of 1 to 256 bytes",
            ));
        }
        self.search(directory_path(path)?, query, limit(count, 50, 100)?)
    }

    /// Exchange an existing visible file only at the reviewed revision.
    /// Reserve the request first. Never blindly retry [`Error::FileRecovery`]
    /// or [`Error::FileUncertain`], since an exchange may have occurred.
    pub fn write_file(&self, path: &str, version: &str, text: &str) -> Result<FileSaved> {
        self.replace(path, version, text)
    }
}

#[cfg(test)]
impl Checkout {
    fn fixture(path: std::path::PathBuf) -> Self {
        Self {
            identity: crate::identity(&path).unwrap(),
            path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use tempfile::tempdir;

    #[test]
    fn text_size_directory_budget_and_lock_limits_are_enforced() {
        let root = tempdir().unwrap();
        let checkout = Checkout::fixture(root.path().to_owned());
        let path = root.path().join("例.txt");
        fs::write(&path, "one").unwrap();
        let version = checkout.read("例.txt", MAX_TEXT).unwrap().version;
        for invalid in ["bad\0text".to_owned(), "x".repeat(MAX_TEXT + 1)] {
            assert!(checkout.replace("例.txt", &version, &invalid).is_err());
        }
        let locked = File::open(&path).unwrap();
        locked.try_lock().unwrap();
        assert!(matches!(
            checkout.replace("例.txt", &version, "two"),
            Err(Error::Busy)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "one");
        assert!(checkout.list("", &mut 0).unwrap().truncated);

        let data = vec![b'x'; MAX_TEXT];
        for n in 0..=MAX_SEARCH / MAX_TEXT {
            fs::write(root.path().join(format!("entry-{n}")), &data).unwrap();
        }
        let result = checkout.search(String::new(), "no matches", 50).unwrap();
        assert!(result.matches.is_empty() && result.truncated);
    }
}
