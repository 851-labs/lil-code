//! Owner-local worktree cleanup and undo. Never infer ownership from a path
//! sent by a client. Never run a reset, a forced removal or a global prune.
#[cfg(test)]
mod tests;
pub(crate) mod worktree;

use crate::{
    App, Change,
    db::{Db, ReceiptKey},
    error::{Error, Result},
    projects::checkout,
    threads::{self, busy},
};
use miso_projects::{Checkpoint, Error as ProjectError, RestorePlan};
use miso_protocol::{
    Access, Ack, Grant, PreviewRestore, RestoreFile, RestorePreview, Review, Thread, Turn,
};
use miso_store::kinds;
use std::sync::{Arc, MutexGuard};

pub(crate) const RESTORE: kinds::Local<Checkpoint> = kinds::Local::new(kinds::private::RESTORE);

impl checkout::Access<'_> {
    pub(crate) fn preview_restore(&self, p: PreviewRestore) -> Result<RestorePreview> {
        self.restore_plan(p).map(RestorePlan::into_preview)
    }

    // Preview and execution always repeat the same ownership checks and
    // reconstruct the selected file from the saved review on this device.
    fn restore_plan(&self, request: PreviewRestore) -> Result<RestorePlan> {
        let root = checkout::trusted(self, &request.project_id, Some(&request.thread_id), true)?;
        let thread: Thread = self.db.read(kinds::THREAD, &request.thread_id)?;
        if thread.status.active() {
            return Err(busy());
        }
        if thread.owner_id != self.db.id()
            || !self.permits_thread(&request.project_id, &thread)
            || thread.access != Access::Edit
        {
            return Err(Error::forbidden());
        }
        // Today's permission cannot retroactively authorize a read-only turn.
        let turn: Turn = self.db.read(kinds::TURN, &request.turn_id)?;
        if turn.thread_id != thread.thread_id
            || turn.owner_id != thread.owner_id
            || turn.turn_id != request.turn_id
        {
            return Err(Error::missing());
        }
        if turn.access != Access::Edit {
            return Err(Error::forbidden());
        }
        let patch = threads::review(
            self.db,
            self.grant,
            Review {
                thread_id: request.thread_id.clone(),
                turn_id: Some(request.turn_id.clone()),
            },
        )?;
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
            .read_local(RESTORE, &request.turn_id)?
            .ok_or_else(unsupported)?;
        Ok(saved.plan(root, &request, &thread.turn_id, change)?)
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
    let access = checkout::Access {
        db: &db,
        grant,
        terminals: &app.terminals,
    };
    let plan = access.restore_plan(PreviewRestore {
        project_id: p.project_id.clone(),
        thread_id: p.thread_id,
        turn_id: p.turn_id,
        path: p.path,
    })?;
    plan.check(&p.expected_state)?;

    key.insert(&db, &serde_json::Value::Null)?;
    let result = match plan.apply(&p.expected_state) {
        Ok(()) => {
            let ack = Ack { ok: true };
            key.complete(&db, &ack)
                .map(|()| ack)
                .map_err(|_| uncertain())
        }
        // A rejected plan or a verified rollback did not apply the change.
        Err(err @ (ProjectError::StaleState | ProjectError::RestoreUnavailable)) => {
            key.release_pending(&db).map_err(|_| uncertain())?;
            return Err(err.into());
        }
        Err(err @ ProjectError::RestoreConflict) => Err(err.into()),
        Err(_) => Err(uncertain()),
    };
    // Refresh after a possibly visible write, even if confirmation failed.
    app.notify(Change::Project(p.project_id));
    result
}

pub(crate) fn uncertain() -> Error {
    Error::conflict(
        "restore_uncertain",
        "Undo may have changed the file. Refresh it and inspect any .miso-restore copy before trying again",
    )
}

fn unsupported() -> Error {
    ProjectError::RestoreUnavailable.into()
}
