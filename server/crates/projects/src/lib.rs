//! Synchronous operations on explicitly trusted local checkouts.
//!
//! Callers authorize the project and any thread, exclude conflicting writers
//! and supply the directory identity recorded when the checkout was bound.
//! Never derive a checkout root or worktree destination from a client path.
//! Run these blocking calls on a worker. The caller owns durable receipts,
//! checkpoint storage, publication and any retries.
//!
//! Start with [`Checkout::open`]. File operations use relative names and
//! no-follow descriptors. [`Checkout::git`] verifies the source repository
//! before exposing branch or index operations. [`Checkout::baseline`] and
//! [`Baseline::finish`] bracket a turn without staging the user's changes.
//!
//! A caller that has already authorized its local project can load a
//! reviewed Git state directly from the binding.
//!
//! ```
//! use std::path::PathBuf;
//! use lil_code_projects::{Checkout, Identity, Result};
//! use lil_code_protocol::GitStatus;
//!
//! fn inspect(project: &str, path: PathBuf, binding: Identity) -> Result<GitStatus> {
//!     let checkout = Checkout::open(path, binding)?;
//!     checkout.git(&checkout)?.status(project, None)
//! }
//! ```
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(clippy::expect_used, clippy::panic, clippy::unwrap_used)
)]

mod error;
mod files;
mod git;
mod protection;
mod restore;
mod vcs;

pub use error::{Error, Result};
pub use files::CommandSources;
pub use git::{Baseline, Changes, run_helper};
pub use protection::safe_patch;
pub use restore::{Checkpoint, Cleanup, CleanupScope, ReservedCleanup, RestorePlan};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
pub use vcs::GitCheckout;

/// Device and inode of a bound directory. Persist on the owning device only.
pub type Identity = (u64, u64);

/// Read a directory's identity without following a final symlink.
pub fn identity(path: &Path) -> Result<Identity> {
    let meta = path
        .symlink_metadata()
        .map_err(|_| Error::CheckoutUnavailable)?;
    if !meta.is_dir() {
        return Err(Error::CheckoutUnavailable);
    }
    Ok((meta.dev(), meta.ino()))
}

/// An authorized checkout root coupled to its previously recorded identity.
///
/// This is a local filesystem guard. The caller still owns access control.
#[derive(Clone, PartialEq, Eq)]
pub struct Checkout {
    path: PathBuf,
    identity: Identity,
}

impl Checkout {
    /// Reject noncanonical paths, aliases and replaced directories. Pass the
    /// identity saved at registration, not one read from an untrusted path.
    pub fn open(path: PathBuf, expected: Identity) -> Result<Self> {
        let checkout = Self {
            path,
            identity: expected,
        };
        checkout.verify_root()?;
        Ok(checkout)
    }

    fn verify_root(&self) -> Result<()> {
        if self.path.canonicalize().ok().as_ref() != Some(&self.path)
            || identity(&self.path)? != self.identity
        {
            return Err(Error::CheckoutUnavailable);
        }
        Ok(())
    }
}
