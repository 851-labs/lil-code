//! Verified undo and managed worktree removal use distinct previews.
mod checkpoint;
mod worktree;

pub(crate) use checkpoint::Snapshot;
pub use checkpoint::{Checkpoint, RestorePlan};
pub use worktree::{Cleanup, CleanupScope, ReservedCleanup};

use crate::{Error, Identity};

fn stale() -> Error {
    Error::StaleState
}

fn unsupported() -> Error {
    Error::RestoreUnavailable
}

fn digest(value: impl AsRef<[u8]>) -> String {
    blake3::hash(value.as_ref()).to_hex().to_string()
}

// A content hash cannot recover resource forks, custom ACLs or other
// extended attributes. macOS generates provenance on new files itself.
fn plain_metadata(f: &std::fs::File) -> bool {
    let mut names = [0u8; 256];
    match rustix::fs::flistxattr(f, &mut names[..]) {
        Ok(n) => names[..n].split(|&b| b == 0).all(|key| {
            key.is_empty() || (cfg!(target_os = "macos") && key == b"com.apple.provenance")
        }),
        Err(rustix::io::Errno::NOTSUP) => true,
        Err(_) => false,
    }
}
