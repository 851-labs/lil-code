//! A workspace brackets the provider lifetime. Capture a baseline before
//! execution and collect the diff afterwards. Isolated chats skip both.

use super::{Job, Provider, Sink, Worktree};
use crate::{
    db::Db,
    error::{Error, Result},
    projects::{checkout, protection},
};
use lil_code_projects::{Baseline, Checkpoint};
use lil_code_protocol::{Access, Location, Patch, Thread};
use tokio::task::spawn_blocking;
use tokio_util::sync::CancellationToken;

pub(super) enum Preparation {
    Interrupted,
    Ready(Workspace),
}

pub(super) enum Workspace {
    Native,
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
    if job.provider.native() && !job.provider.project() {
        if !matches!(job.thread.agent.as_str(), "codex" | "claude")
            || job.thread.access != Access::Read
            || !matches!(job.thread.location, Location::Local)
            || job.worktree.is_some()
        {
            return Err(Error::invalid(
                "Native sign-in requires a read-only Local thread",
            ));
        }
        return Ok(Preparation::Ready(Workspace::Native));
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
        let checkout = checkout::bound(
            &*sink.app.lock()?,
            folder,
            &sink.thread.project_id,
            Some(&sink.thread.thread_id),
        )?;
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
    pub(super) async fn review(self, sink: &Sink, provider: &Provider) -> Review {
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
            provider.protect_patch(&mut review.patch);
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
            db.remember("restore", turn_id, checkpoint)?;
            db.prune_checkpoints(128)?;
        }
        Ok(())
    }
}
