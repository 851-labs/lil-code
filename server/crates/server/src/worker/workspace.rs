//! A workspace brackets the provider lifetime. Capture a baseline before
//! execution and collect the diff afterwards. Native sign-in skips both.

use super::{Job, Sink, redaction::protect_patch};
use crate::{
    db::Db,
    error::{Error, Result},
    git, protection,
    restore::{Checkpoint, Snapshot},
};
use lil_code_protocol::{Access, Location, Patch, Thread};
use tokio::task::spawn_blocking;
use tokio_util::sync::CancellationToken;

pub(super) enum Preparation {
    Interrupted,
    Ready(Workspace),
}

pub(super) enum Workspace {
    Native,
    Checkout {
        baseline: git::Baseline,
        snapshot: Option<Snapshot>,
    },
}

pub(super) async fn prepare(
    job: &Job,
    sink: &Sink,
    cancel: &CancellationToken,
) -> Result<Preparation> {
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }
    if job.native_login {
        if !matches!(job.thread.agent.as_str(), "codex" | "claude")
            || job.thread.access != Access::Read
            || !matches!(job.thread.location, Location::Local)
            || !job.credential.is_empty()
        {
            return Err(Error::invalid(
                "Native sign-in requires a read-only Local thread",
            ));
        }
        return Ok(Preparation::Ready(Workspace::Native));
    }

    if job.setup
        && let Location::NewWorktree { base } = &job.thread.location
    {
        create_worktree(job, base, sink, cancel).await?;
    }
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }

    let folder = job.folder.clone();
    let edit = job.thread.access == Access::Edit;
    spawn_blocking(move || {
        let baseline = git::baseline(&folder)?;
        let snapshot = if edit {
            Snapshot::capture(&folder).ok()
        } else {
            None
        };
        Ok(Preparation::Ready(Workspace::Checkout {
            baseline,
            snapshot,
        }))
    })
    .await
    .map_err(|_| Error::internal())?
}

async fn create_worktree(
    job: &Job,
    base: &str,
    sink: &Sink,
    cancel: &CancellationToken,
) -> Result<()> {
    let root = job.root.clone();
    let base = base.to_owned();
    let sink = sink.clone();
    let cancel = cancel.clone();
    // Once Git starts, its durable setup must finish in this same blocking
    // task even if shutdown drops the async waiter.
    spawn_blocking(move || {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let sha = git::prepare(&root, &sink.folder, &base)?;
        sink.worktree_ready(sha)
    })
    .await
    .map_err(|_| Error::internal())?
}

impl Workspace {
    pub(super) async fn review(self, sink: &Sink, key: &str) -> Review {
        let mut review = Review::unavailable(&sink.thread);
        let Self::Checkout { baseline, snapshot } = self else {
            return review;
        };

        let folder = sink.folder.clone();
        let result = spawn_blocking(move || {
            let changes = git::changes(&folder, &baseline).ok()??;
            let checkpoint = snapshot.and_then(|s| s.finish(&folder, &changes.files).ok());
            Some((changes, checkpoint))
        })
        .await;

        // A missing checkpoint does not invalidate the diff. Neither a failed
        // diff nor a failed checkpoint changes the provider's outcome.
        if let Ok(Some((changes, checkpoint))) = result {
            review.checkpoint = checkpoint;
            review.patch.omitted = changes.omitted;
            review.patch.files = changes.files;
            review.patch.preexisting = changes.preexisting;
            review.patch.available = true;
            protect_patch(&mut review.patch, key);
        }
        review
    }
}

pub(super) struct Review {
    patch: Patch,
    checkpoint: Option<Checkpoint>,
}

impl Review {
    pub(super) fn unavailable(thread: &Thread) -> Self {
        Self {
            patch: Patch {
                thread_id: thread.thread_id.clone(),
                turn_id: thread.turn_id.clone(),
                owner_id: thread.owner_id.clone(),
                files: vec![],
                preexisting: vec![],
                omitted: false,
                available: false,
            },
            checkpoint: None,
        }
    }

    /// Recheck links inside the final transaction, including on each retry.
    pub(super) fn save(&self, db: &Db, turn_id: &str) -> Result<()> {
        if !protection::safe_patch(db, &self.patch)? {
            return db.put("patch", turn_id, &protection::unavailable(&self.patch));
        }
        db.put("patch", turn_id, &self.patch)?;
        if self.patch.available
            && let Some(checkpoint) = &self.checkpoint
        {
            checkpoint.save(db, turn_id)?;
        }
        Ok(())
    }
}
