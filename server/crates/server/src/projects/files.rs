//! Resolve checkout authority before handling any client path.
//! Directory descriptors and version checks are confined to the file modules.
mod access;
mod browse;
mod save;

use crate::{Change, Error, Result, api::Call};
use access::directory_path;
use lil_code_protocol::{
    FileList, FileMatches, FileSaved, FileState, FileText, ListFiles, ReadFile, SearchFiles,
    WatchFile, WriteFile,
};
use std::path::PathBuf;

const MAX_TEXT: usize = 256 * 1024;
const MAX_SEARCH: usize = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 2048;

fn limit(value: Option<usize>, default: usize, max: usize) -> Result<usize> {
    let limit = value.unwrap_or(default);
    if !(1..=max).contains(&limit) {
        return Err(Error::invalid("Limit outside the supported range"));
    }
    Ok(limit)
}

struct Checkout {
    path: PathBuf,
    identity: (u64, u64),
}

impl Call<'_> {
    fn files(&self, project: &str, thread: Option<&str>, write: bool) -> Result<Checkout> {
        let path = crate::projects::checkout::resolve(self, project, thread, write)?;
        // Tie the opened descriptor to the registered inode, including if the
        // directory is replaced between checkout resolution and openat.
        let identity = match thread {
            Some(id) => self.db.local("checkoutIdentity", id)?,
            None => self.db.local("bindingIdentity", project)?,
        }
        .ok_or_else(access::unavailable)?;
        Ok(Checkout { path, identity })
    }

    pub(crate) fn list_files(&self, p: ListFiles) -> Result<FileList> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        let path = directory_path(p.path)?;
        let limit = limit(p.limit, 200, 500)?;
        let mut remaining = MAX_ENTRIES;
        let mut list = checkout.list(&path, &mut remaining)?;
        list.truncated |= list.entries.len() > limit;
        list.entries.truncate(limit);
        Ok(list)
    }

    pub(crate) fn read_file(&self, p: ReadFile) -> Result<FileText> {
        self.files(&p.project_id, p.thread_id.as_deref(), false)?
            .read(&p.path, MAX_TEXT)
    }

    pub(crate) fn watch_file(&self, p: WatchFile) -> Result<FileState> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        let version = match checkout.read(&p.path, MAX_TEXT) {
            Ok(file) => Some(file.version),
            Err(Error {
                code: "not_found", ..
            }) => None,
            Err(e) => return Err(e),
        };
        Ok(FileState {
            path: p.path,
            exists: version.is_some(),
            changed: version != p.version,
            version,
        })
    }

    pub(crate) fn search_files(&self, p: SearchFiles) -> Result<FileMatches> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), false)?;
        if p.query.trim().is_empty() || p.query.len() > 256 || p.query.contains(['\r', '\n', '\0'])
        {
            return Err(Error::invalid(
                "Choose a single-line query of 1 to 256 bytes",
            ));
        }
        checkout.search(directory_path(p.path)?, &p.query, limit(p.limit, 50, 100)?)
    }

    pub(crate) fn write_file(&mut self, p: WriteFile) -> Result<FileSaved> {
        let checkout = self.files(&p.project_id, p.thread_id.as_deref(), true)?;
        let saved = checkout.replace(&p.path, &p.version, &p.text)?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(saved)
    }
}

#[cfg(test)]
impl Checkout {
    fn fixture(path: PathBuf) -> Self {
        Self {
            identity: crate::projects::checkout::identity(&path).unwrap(),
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
            Err(Error { code: "busy", .. })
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
