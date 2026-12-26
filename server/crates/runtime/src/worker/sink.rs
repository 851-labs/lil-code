//! Durable writes for one turn. Revalidate the turn and owner inside every
//! transaction. A stopping turn can only finish setup or commit its result.

use super::{Job, Outcome, Provider, Review};
use crate::{
    App, Change,
    db::Db,
    error::Result,
    projects::checkout::{absent, bound, identity},
    threads::{queue, set_status, stale},
};
use miso_protocol::{Access, Location, Status, Thread, Turn};
use miso_store::kinds;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::time::sleep;

#[derive(Clone)]
pub(crate) struct Sink {
    pub(super) client_id: String,
    pub(super) provider: Provider,
    pub(crate) app: Arc<App>,
    pub(super) thread: Thread,
    pub(super) folder: PathBuf,
}

impl Sink {
    pub(super) fn new(app: Arc<App>, job: &Job) -> Self {
        Self {
            client_id: job.client_id.clone(),
            provider: job.provider.clone(),
            app,
            thread: job.thread.clone(),
            folder: job.folder.clone(),
        }
    }

    /// Read the live records. The launch snapshot is only an identity fence.
    pub(crate) fn current(&self, db: &Db) -> Result<(Thread, Turn)> {
        let thread: Thread = db.get(kinds::THREAD, &self.thread.thread_id)?;
        if thread.turn_id != self.thread.turn_id
            || thread.owner_id != db.id()
            || !thread.status.active()
        {
            return Err(stale());
        }
        let turn = db.get(kinds::TURN, &thread.turn_id)?;
        Ok((thread, turn))
    }

    /// Recheck the provider and the live head on admission, authority
    /// changes and durable boundaries. The fake agent has no credentials.
    pub(super) fn output(&self, db: &Db) -> Result<Thread> {
        if self.app.shutdown.is_cancelled() {
            return Err(stale());
        }
        if !matches!(self.provider, Provider::Fake) {
            return self.authorize_turn(db);
        }
        let (thread, turn) = self.current(db)?;
        if thread.status == Status::Stopping
            || thread.status != turn.status
            || thread.project_id != self.thread.project_id
            || thread.account_id != self.thread.account_id
        {
            return Err(stale());
        }
        Ok(thread)
    }

    /// A tool or accepted instruction and its preceding text must either
    /// both commit or both remain absent from durable history.
    pub(super) fn boundary(&self, next: impl FnOnce(&Db, &Thread) -> Result<()>) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.transaction()?;
        let thread = self.output(&db)?;
        self.app.live.save(&db, &thread.turn_id)?;
        next(&db, &thread)?;
        tx.commit()?;
        self.app.live.forget(&thread.turn_id);
        self.app.notify(Change::thread(&thread));
        Ok(())
    }

    /// A periodic save keeps the message open. At the message size limit,
    /// the next piece starts a fresh item. Neither save needs another hint.
    pub(super) fn checkpoint(&self, end_message: bool) -> Result<()> {
        let id = &self.thread.turn_id;
        let db = self.app.lock()?;
        if !end_message && !self.app.live.dirty(id) {
            return Ok(());
        }
        let tx = db.transaction()?;
        self.output(&db)?;
        self.app.live.save(&db, id)?;
        tx.commit()?;
        if end_message {
            self.app.live.forget(id);
        } else {
            self.app.live.saved(id);
        }
        Ok(())
    }

    pub(super) async fn save_while_running(&self) {
        loop {
            sleep(Duration::from_secs(1)).await;
            if self.checkpoint(false).is_err() {
                return;
            }
        }
    }

    /// Only publish progress after the write has committed.
    pub(crate) fn change(
        &self,
        op: impl FnOnce(&Db, &mut Thread, &mut Turn) -> Result<()>,
    ) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.transaction()?;
        let (mut thread, mut turn) = self.current(&db)?;
        if thread.status == Status::Stopping {
            return Err(stale());
        }
        op(&db, &mut thread, &mut turn)?;
        tx.commit()?;
        self.app.notify(Change::thread(&thread));
        Ok(())
    }

    // Resolve the binding and the live turn together. Cancellation can
    // commit while a worker is waiting for the profile lock.
    pub(super) fn worktree_source(&self, root: PathBuf) -> Result<Option<miso_projects::Checkout>> {
        let db = self.app.lock()?;
        let (thread, _) = self.current(&db)?;
        if thread.status == Status::Stopping {
            return Ok(None);
        }
        if thread.access == Access::None || thread.access != self.thread.access {
            return Err(absent());
        }
        if !matches!(self.provider, Provider::Fake) {
            self.authorize_turn(&db)?;
        }
        let project = thread.project_id.as_deref().ok_or_else(absent)?;
        Ok(Some(bound(&db, root, project, None)?))
    }

    // Worktree creation can finish while the turn is stopping. Record that
    // completed filesystem change without reopening the turn for output.
    pub(super) fn worktree_ready(&self, sha: String) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.transaction()?;
        let (mut thread, _) = self.current(&db)?;
        let id = &thread.thread_id;
        if !matches!(thread.location, Location::NewWorktree { .. })
            || thread.base_commit.is_some()
            || self.folder != db.profile().join("worktrees").join(id)
            || db.local(kinds::CHECKOUT, id)?.as_ref() != Some(&self.folder)
        {
            return Err(absent());
        }
        db.remember(kinds::CHECKOUT_IDENTITY, id, &identity(&self.folder)?)?;
        thread.base_commit = Some(sha);
        db.put(kinds::THREAD, id, &thread)?;
        tx.commit()?;
        self.app.notify(Change::thread(&thread));
        Ok(())
    }

    /// Retry finalization without re-running the worker. A missing review
    /// must pause the queue even if the provider finished successfully.
    pub(super) async fn finish(&self, outcome: Outcome, review: Review) {
        for delay in [0, 50, 250, 1000] {
            if delay != 0 {
                sleep(Duration::from_millis(delay)).await;
            }
            if self.complete(outcome, &review).is_ok() {
                return;
            }
        }

        let fallback = Review::unavailable(&self.thread);
        let status = match outcome {
            Outcome::Completed => Outcome::Interrupted,
            other => other,
        };
        if self.complete(status, &fallback).is_err() {
            eprintln!(
                "Could not persist final turn state. Restart to recover the interrupted turn."
            );
        }
    }

    fn complete(&self, outcome: Outcome, review: &Review) -> Result<()> {
        let db = self.app.lock()?;
        let tx = db.transaction()?;
        let (mut thread, mut turn) = self.current(&db)?;
        let status = match outcome {
            _ if thread.status == Status::Stopping => Status::Cancelled,
            Outcome::Completed => Status::Completed,
            Outcome::Interrupted => Status::Interrupted,
            Outcome::Failed(code) => {
                if code == "reauth_required" {
                    db.login_rejected(&thread.thread_id, turn.number)?;
                }
                turn.error = Some(code.into());
                Status::Failed
            }
        };
        self.app.live.save(&db, &turn.turn_id)?;
        review.save(&db, &turn.turn_id)?;
        db.clear_prompts(&turn.turn_id)?;
        set_status(&db, &mut thread, &mut turn, status)?;
        let advance = queue::settle(&db, &thread)?;
        tx.commit()?;
        self.app.live.forget(&turn.turn_id);
        if status != Status::Completed {
            self.app.sessions.retire(&thread.thread_id, &turn.turn_id);
        }

        if advance {
            queue::advance(&self.app, &db, &thread);
        }
        self.app.notify(Change::thread(&thread));
        Ok(())
    }
}
