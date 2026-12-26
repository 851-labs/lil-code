//! Only the owner can resolve a signed review to a local checkout.
use crate::{Result, db::Db};
use miso_projects::Checkout;
use miso_protocol::Patch;

/// Validate both reviewed and preexisting paths before serving a saved patch.
/// A replaced local checkout fails closed. An absent one has only name checks.
pub(crate) fn safe_patch(db: &Db, patch: &Patch) -> Result<bool> {
    // Signed history can outlive a checkout or be forwarded by a device
    // that never had it. Do not resolve a remote author's paths locally.
    let mut root = None;
    if patch.owner_id == db.id()
        && let miso_store::ThreadBinding {
            path: Some(path),
            identity,
            ..
        } = db.thread_binding(&patch.thread_id)?
    {
        match path.symlink_metadata() {
            Ok(_) => {
                let Some(id) = identity else {
                    return Ok(false);
                };
                let Ok(checkout) = Checkout::open(path, id) else {
                    return Ok(false);
                };
                root = Some(checkout);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Ok(false),
        }
    }
    Ok(miso_projects::safe_patch(root.as_ref(), patch))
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
