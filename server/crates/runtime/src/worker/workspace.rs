//! A workspace brackets the provider lifetime. Capture a baseline before
//! execution and collect the diff afterwards. Isolated chats skip both.

use super::{Job, Provider, Sink, Worktree};
use crate::{
    db::Db,
    error::{Error, Result},
    projects::{checkout, protection, restore::RESTORE},
};
use miso_projects::{Baseline, Checkpoint};
use miso_protocol::{Access, Patch, Thread};
use miso_store::kinds;
use tokio::task::spawn_blocking;
use tokio_util::sync::CancellationToken;

pub(super) enum Preparation {
    Interrupted,
    Ready(Workspace),
}

pub(super) enum Workspace {
    Isolated,
    Checkout(Baseline),
}

pub(super) async fn prepare(
    job: &Job,
    sink: &Sink,
    cancel: &CancellationToken,
) -> Result<Preparation> {
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }
    // Never let a missing path resolve to the server's current directory.
    // A conversation may retain its project assignment while access is off.
    if job.thread.access == Access::None {
        if job.worktree.is_some() || !job.folder.as_os_str().is_empty() {
            return Err(Error::forbidden());
        }
        return Ok(Preparation::Ready(Workspace::Isolated));
    }
    if !job.folder.is_absolute()
        || job.thread.project_id.is_none()
        || (job.provider.native() && !job.provider.project(job.thread.access))
    {
        return Err(Error::forbidden());
    }
    if let Some(worktree) = &job.worktree {
        create_worktree(worktree, sink, cancel).await?;
    }
    if cancel.is_cancelled() {
        return Ok(Preparation::Interrupted);
    }

    let folder = job.folder.clone();
    let edit = job.thread.access == Access::Edit;
    let sink = sink.clone();
    spawn_blocking(move || {
        let checkout = {
            let db = sink.app.lock()?;
            if !matches!(sink.provider, Provider::Fake) {
                sink.authorize_turn(&db)?;
            }
            let project = sink
                .thread
                .project_id
                .as_deref()
                .ok_or_else(Error::forbidden)?;
            checkout::bound(&db, folder, project, Some(&sink.thread.thread_id))?
        };
        Ok(Preparation::Ready(Workspace::Checkout(
            checkout.baseline(edit)?,
        )))
    })
    .await
    .map_err(|_| Error::internal())?
}

async fn create_worktree(
    worktree: &Worktree,
    sink: &Sink,
    cancel: &CancellationToken,
) -> Result<()> {
    let root = worktree.root.clone();
    let base = worktree.base.clone();
    let sink = sink.clone();
    let cancel = cancel.clone();
    // Once Git starts, its durable setup must finish in this same blocking
    // task even if shutdown drops the async waiter.
    spawn_blocking(move || {
        if cancel.is_cancelled() {
            return Ok(());
        }
        let Some(checkout) = sink.worktree_source(root)? else {
            return Ok(());
        };
        if cancel.is_cancelled() {
            return Ok(());
        }
        let sha = checkout.prepare_worktree(&sink.folder, &base)?;
        sink.worktree_ready(sha)
    })
    .await
    .map_err(|_| Error::internal())?
}

impl Workspace {
    pub(super) async fn review(self, sink: &Sink) -> Review {
        let mut review = Review::unavailable(&sink.thread);
        let Self::Checkout(baseline) = self else {
            return review;
        };

        let result = spawn_blocking(move || baseline.finish()).await;

        // A missing checkpoint does not invalidate the diff. Neither a failed
        // diff nor a failed checkpoint changes the provider's outcome.
        if let Ok(Ok(Some(changes))) = result {
            review.checkpoint = changes.checkpoint;
            review.patch.omitted = changes.omitted;
            review.patch.files = changes.files;
            review.patch.preexisting = changes.preexisting;
            review.patch.available = true;
            sink.provider.protect_patch(&mut review.patch);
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
        if self.patch.available && !protection::safe_patch(db, &self.patch)? {
            return db.put(kinds::PATCH, turn_id, &protection::unavailable(&self.patch));
        }
        db.put(kinds::PATCH, turn_id, &self.patch)?;
        if self.patch.available
            && let Some(checkpoint) = &self.checkpoint
        {
            db.remember(RESTORE, turn_id, checkpoint)?;
            db.prune_checkpoints(128)?;
        }
        Ok(())
    }
}
