//! Common exclusions for project files, Git selections and durable reviews.
//! This classifies names and filesystem aliases. It cannot detect a credential
//! pasted into arbitrary source text.
mod checked;
mod names;

pub(crate) use checked::{Checked, Contents};
pub(crate) use names::sensitive;

use crate::Checkout;
use lil_code_protocol::Patch;

/// Check every reviewed and preexisting path, including filesystem aliases
/// when a local checkout exists. Use `None` only for absent or remote roots.
/// A replaced checkout must be rejected by the caller, never treated as absent.
pub fn safe_patch(root: Option<&Checkout>, patch: &Patch) -> bool {
    if root.is_some_and(|checkout| checkout.verify_root().is_err()) {
        return false;
    }
    let mut paths = patch
        .files
        .iter()
        .map(|f| &f.path)
        .chain(&patch.preexisting);
    paths.all(|path| match root {
        Some(checkout) => Checked::new(&checkout.path, path).is_ok(),
        None => !sensitive(path),
    })
}
