//! Owner-local worktree cleanup and undo. Never infer ownership from a path
//! sent by a client. Never run a reset, a forced removal or a global prune.
mod checkpoint;
mod worktree;

pub(crate) use checkpoint::{Checkpoint, Snapshot};

use crate::{
    Change,
    api::Call,
    error::{Error, Result},
    projects::checkout,
    threads::busy,
};
use checkpoint::Plan;
use lil_code_protocol::{Access, Ack, PreviewRestore, RestoreFile, RestorePreview, Review, Thread};

type Identity = (u64, u64);

impl Call<'_> {
    pub(crate) fn preview_restore(&self, p: PreviewRestore) -> Result<RestorePreview> {
        self.restore_plan(p).map(|plan| plan.preview)
    }

    pub(crate) fn restore_file(&mut self, p: RestoreFile) -> Result<Ack> {
        let plan = self.restore_plan(PreviewRestore {
            project_id: p.project_id.clone(),
            thread_id: p.thread_id,
            turn_id: p.turn_id,
            path: p.path,
        })?;
        if plan.preview.expected_state != p.expected_state {
            return Err(stale());
        }
        plan.apply()?;
        self.changed = Some(Change::Project(p.project_id));
        Ok(Ack { ok: true })
    }

    // Preview and execution always repeat the same ownership checks and
    // reconstruct the selected file from the saved review on this device.
    fn restore_plan(&self, request: PreviewRestore) -> Result<Plan> {
        let root = checkout::resolve(self, &request.project_id, Some(&request.thread_id), true)?;
        let thread: Thread = self.db.get("thread", &request.thread_id)?;
        if thread.status.active() {
            return Err(busy());
        }
        if thread.owner_id != self.db.id()
            || thread.project_id != request.project_id
            || thread.access != Access::Edit
        {
            return Err(Error::forbidden());
        }
        let patch = self.review(Review {
            thread_id: request.thread_id.clone(),
            turn_id: Some(request.turn_id.clone()),
        })?;
        if !patch.available {
            return Err(unsupported());
        }
        let change = patch
            .files
            .into_iter()
            .find(|f| f.path == request.path)
            .ok_or_else(unsupported)?;
        let saved = self
            .db
            .local::<Checkpoint>("restore", &request.turn_id)?
            .ok_or_else(unsupported)?;
        saved.plan(root, &request, &thread.turn_id, change)
    }
}

fn stale() -> Error {
    Error::conflict("stale_state", "Checkout changed. Get a new preview")
}

fn unsupported() -> Error {
    Error::conflict(
        "restore_unavailable",
        "No verified complete text checkpoint for this file",
    )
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
