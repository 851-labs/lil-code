//! Common exclusions for project files, Git selections and durable reviews.
//! This classifies names and filesystem aliases. It cannot detect a credential
//! pasted into arbitrary source text.
mod checked;
mod names;

pub(crate) use checked::{Checked, Contents};
pub(crate) use names::sensitive;

use crate::{Result, db::Db};
use lil_code_protocol::Patch;
use std::{os::unix::fs::MetadataExt, path::Path};

/// Validate both reviewed and preexisting paths before serving a saved patch.
/// A replaced local checkout fails closed. An absent one has only name checks.
pub(crate) fn safe_patch(db: &Db, patch: &Patch) -> Result<bool> {
    // Signed history can outlive a checkout or be forwarded by a device
    // that never had it. Do not resolve a remote author's paths locally.
    let mut root = None;
    if patch.owner_id == db.id()
        && let Some(path) = db.local::<String>("checkout", &patch.thread_id)?
    {
        match Path::new(&path).symlink_metadata() {
            Ok(m)
                if m.is_dir()
                    && db.local("checkoutIdentity", &patch.thread_id)?
                        == Some((m.dev(), m.ino())) =>
            {
                root = Some(path)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Ok(false),
        }
    }
    let mut paths = patch
        .files
        .iter()
        .map(|f| &f.path)
        .chain(&patch.preexisting);
    Ok(paths.all(|p| match &root {
        Some(folder) => Checked::new(Path::new(folder), p).is_ok(),
        None => !sensitive(p),
    }))
}

/// Keep the review identity while withholding every file and path.
pub(crate) fn unavailable(patch: &Patch) -> Patch {
    Patch {
        thread_id: patch.thread_id.clone(),
        turn_id: patch.turn_id.clone(),
        owner_id: patch.owner_id.clone(),
        files: vec![],
        preexisting: vec![],
        available: false,
        omitted: false,
    }
}
