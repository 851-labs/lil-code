//! Pin the registered project directory and limit delegated readers to exact
//! versions approved on this device. Discovery of other files is owner-only.
use super::{
    Approvals, KIND, invalid,
    manifest::{ManifestPath, ROOTS, package_name},
};
use crate::{App, Error, Result, projects::checkout};
use miso_protocol::{Extension, ExtensionContent, Extensions, Grant};
use miso_store::kinds;
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, sync::Arc};

const MAX_BYTES: usize = 64 * 1024;
const MAX_SCAN: usize = 256;
const MAX_COUNT: usize = 64;

fn stale() -> Error {
    Error::conflict(
        "extension_changed",
        "Inspect and review the current extension again",
    )
}

fn snapshot(app: &Arc<App>, grant: &Grant, project: &str) -> Result<Local> {
    let db = app.lock()?;
    if grant.client_id != "owner" {
        let key = db
            .read_local(kinds::CLIENT_ID, &grant.client_id)?
            .ok_or_else(Error::auth)?;
        let current = db
            .read_local(kinds::CLIENT, &key)?
            .ok_or_else(Error::auth)?;
        if !current.allows("extension") || current.project_id.as_deref() != Some(project) {
            return Err(Error::forbidden());
        }
    }
    let access = checkout::Access {
        db: &db,
        grant,
        terminals: &app.terminals,
    };
    Local::open(&access, project)
}

// Drop the database lock during file I/O and parsing. Recheck the live client,
// project identity and local permissions before returning the result.
pub(super) fn read<T>(
    app: &Arc<App>,
    grant: &Grant,
    project: &str,
    inspect: impl FnOnce(&Local) -> Result<T>,
) -> Result<T> {
    let before = snapshot(app, grant, project)?;
    let result = inspect(&before)?;
    let after = snapshot(app, grant, project)?;
    if before.approved != after.approved || before.identity != after.identity {
        return Err(stale());
    }
    Ok(result)
}

pub(super) struct Local {
    dir: File,
    identity: (u64, u64),
    approved: Approvals,
    owner: bool,
}

impl Local {
    pub(super) fn open(access: &checkout::Access<'_>, project: &str) -> Result<Self> {
        let root = checkout::resolve(access, project, None, false)?;
        let identity = access
            .db
            .read_local(kinds::BINDING_IDENTITY, project)?
            .ok_or_else(stale)?;
        let dir = File::from(
            open(
                &root,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| stale())?,
        );
        let meta = dir.metadata().map_err(|_| stale())?;
        if (meta.dev(), meta.ino()) != identity {
            return Err(stale());
        }
        Ok(Self {
            dir,
            identity,
            approved: access.db.read_local(KIND, project)?.unwrap_or_default(),
            owner: access.grant.allows("admin"),
        })
    }

    // Every path component is checked against the fixed layout before use.
    // Resolve each separately under a pinned directory fd with no symlinks.
    fn file(&self, path: &str, directory: bool) -> Result<File> {
        let mut current = self.dir.try_clone().map_err(|_| Error::internal())?;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
            if directory || parts.peek().is_some() {
                flags |= OFlags::DIRECTORY
            }
            current = File::from(
                openat(&current, part, flags, Mode::empty()).map_err(|_| Error::missing())?,
            );
        }
        Ok(current)
    }

    fn source(&self, manifest: &ManifestPath<'_>) -> Result<String> {
        let file = self.file(manifest.path(), false)?;
        let meta = file.metadata().map_err(|_| invalid())?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_BYTES as u64 {
            return Err(invalid());
        }
        let mut source = String::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut source)
            .map_err(|_| invalid())?;
        if source.len() > MAX_BYTES || source.contains('\0') {
            return Err(invalid());
        }
        Ok(source)
    }

    pub(super) fn inspect(&self, path: &str) -> Result<ExtensionContent> {
        if !self.owner && !self.approved.contains_key(path) {
            return Err(Error::forbidden());
        }
        let manifest = ManifestPath::new(path)?;
        let source = self.source(&manifest)?;
        // Bind approval to the original bytes, before any CRLF normalization.
        let digest =
            blake3::hash(&serde_json::to_vec(&(self.identity, path, &source))?).to_string();
        let enabled = self.approved.get(path) == Some(&digest);
        if !self.owner && !enabled {
            return Err(stale());
        }
        manifest.parse(&source, digest, enabled)
    }

    pub(super) fn approve(&mut self, path: String, digest: String) -> Result<&Approvals> {
        if self.inspect(&path)?.extension.digest != digest {
            return Err(stale());
        }
        self.approved.insert(path, digest);
        if self.approved.len() > MAX_COUNT {
            return Err(Error::invalid("Too many enabled extensions"));
        }
        Ok(&self.approved)
    }

    pub(super) fn list(&self) -> Extensions {
        let mut entries = vec![];
        let mut stale = vec![];

        for path in self.approved.keys() {
            match self.inspect(path) {
                Ok(content) if content.extension.enabled => entries.push(content.extension),
                item if self.owner => {
                    stale.push(path.clone());
                    if let Ok(content) = item {
                        entries.push(content.extension)
                    }
                }
                _ => {}
            }
        }
        // Scoped clients see no information about unapproved directories.
        let truncated = self.owner && self.discover(&mut entries);
        entries.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Extensions {
            entries,
            stale,
            truncated,
        }
    }

    fn discover(&self, entries: &mut Vec<Extension>) -> bool {
        let mut truncated = false;
        let mut remaining = MAX_SCAN;
        for &(root, filenames) in ROOTS {
            let Ok(dir) = self.file(root, true) else {
                continue;
            };
            let Ok(names) = Dir::new(dir) else { continue };
            for item in names {
                if remaining == 0 {
                    return true;
                }
                remaining -= 1;
                let Ok(item) = item else {
                    truncated = true;
                    break;
                };
                let Ok(folder) = item.file_name().to_str() else {
                    continue;
                };
                if !package_name(folder) {
                    continue;
                }
                for filename in filenames {
                    let path = format!("{root}/{folder}/{filename}");
                    if self.approved.contains_key(&path) {
                        continue;
                    }
                    if entries.len() == MAX_COUNT {
                        return true;
                    }
                    if let Ok(content) = self.inspect(&path) {
                        entries.push(content.extension);
                    }
                }
            }
        }

        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use miso_protocol::Issued;
    use serde_json::json;
    use std::fs;

    #[test]
    fn delegated_reads_check_the_exact_source_before_parsing_it() {
        let root = tempfile::tempdir().unwrap();
        let path = "skills/review/SKILL.md";
        let file = root.path().join(path);
        let source = "---\nname: review\ndescription: Check\n---\nReview.\n";
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, source).unwrap();
        let mut local = Local {
            dir: File::open(root.path()).unwrap(),
            identity: crate::projects::checkout::identity(root.path()).unwrap(),
            approved: Approvals::new(),
            owner: true,
        };
        let digest = local.inspect(path).unwrap().extension.digest;
        local.approved.insert(path.into(), digest);
        local.owner = false;
        assert!(local.inspect(path).unwrap().extension.enabled);

        for changed in [source.replace('\n', "\r\n"), "not a manifest".to_owned()] {
            fs::write(&file, changed).unwrap();
            assert!(matches!(local.inspect(path), Err(e) if e.code == "extension_changed"));
            let visible = local.list();
            assert!(visible.entries.is_empty() && visible.stale.is_empty());
        }
        assert!(matches!(local.inspect("../invalid"), Err(e) if e.code == "forbidden"));
    }

    #[tokio::test]
    async fn revocation_during_a_read_discards_the_result() {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("checkout");
        fs::create_dir(&checkout).unwrap();
        let (_runtime, _, control) = crate::open(
            &root.path().join("profile"),
            "isolated extension test",
            crate::Providers::default(),
            Some(([127, 0, 0, 1], 30123).into()),
            true,
        )
        .await
        .unwrap();
        let app = control.app();
        let project = app
            .execute(
                app.owner,
                "project.register",
                json!({"requestId":"register","path":checkout,"trusted":true}),
            )
            .unwrap();
        let id = project["projectId"].as_str().unwrap();
        let issued: Issued = serde_json::from_value(
            app.execute(
                app.owner,
                "client.issue",
                json!({"requestId":"reader", "projectId":id, "scopes":["extension"]}),
            )
            .unwrap(),
        )
        .unwrap();
        let token = blake3::hash(issued.token.as_bytes());
        let grant =
            crate::api::authenticate(&app.lock().unwrap(), &app.owner, token.as_bytes()).unwrap();

        let result = read(&app, &grant, id, |local| {
            let entries = local.list();
            assert!(
                app.try_lock().unwrap().is_some(),
                "file reads must release the profile lock"
            );
            app.execute(
                app.owner,
                "client.revoke",
                json!({"requestId":"revoke","clientId":issued.client_id}),
            )?;
            Ok(entries)
        });
        assert!(matches!(result, Err(e) if e.code == "unauthorized"));
    }
}
