//! Owner-local worktree cleanup and undo. Never infer ownership from a path
//! sent by a client. Never run a reset, a forced removal or a global prune.
mod checkpoint;
#[cfg(test)]
mod tests;
mod worktree;

pub(crate) use checkpoint::{Checkpoint, Snapshot};

use crate::{
    App, Change,
    api::Call,
    db::{Db, ReceiptKey},
    error::{Error, Result},
    projects::checkout,
    threads::busy,
};
use checkpoint::Plan;
use lil_code_protocol::{
    Access, Ack, Grant, PreviewRestore, RestoreFile, RestorePreview, Review, Thread,
};
use std::sync::{Arc, MutexGuard};

type Identity = (u64, u64);

impl Call<'_> {
    pub(crate) fn preview_restore(&self, p: PreviewRestore) -> Result<RestorePreview> {
        self.restore_plan(p).map(|plan| plan.preview)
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

/// SQLite cannot roll a filesystem rename back. Commit a reservation before
/// touching the file and hold the profile lock until the outcome is known.
/// A crash in between leaves an explicit instruction to inspect the file.
pub(crate) fn restore_file(
    app: &Arc<App>,
    db: MutexGuard<'_, Db>,
    grant: &Grant,
    p: RestoreFile,
    key: &ReceiptKey<'_>,
) -> Result<Ack> {
    let plan = Call::new(app, &db, grant).restore_plan(PreviewRestore {
        project_id: p.project_id.clone(),
        thread_id: p.thread_id,
        turn_id: p.turn_id,
        path: p.path,
    })?;
    if plan.preview.expected_state != p.expected_state {
        return Err(stale());
    }

    key.insert(&db, &serde_json::Value::Null)?;
    let result = match plan.apply() {
        Ok(()) => {
            let ack = Ack { ok: true };
            key.complete(&db, &ack)
                .map(|()| ack)
                .map_err(|_| uncertain())
        }
        // A rejected plan or a verified rollback did not apply the change.
        Err(err) if matches!(err.code, "stale_state" | "restore_unavailable") => {
            key.release_pending(&db).map_err(|_| uncertain())?;
            return Err(err);
        }
        Err(err) if err.code == "restore_conflict" => Err(err),
        Err(_) => Err(uncertain()),
    };
    // Refresh after a possibly visible write, even if confirmation failed.
    app.notify(Change::Project(p.project_id));
    result
}

pub(crate) fn uncertain() -> Error {
    Error::conflict(
        "restore_uncertain",
        "Undo may have changed the file. Refresh it and inspect any .lil-restore copy before trying again",
    )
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
