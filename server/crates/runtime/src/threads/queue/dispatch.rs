//! Completion first saves a paused checkpoint. Dispatch then claims the
//! head and writes its turn in a second transaction under the same lock.

use super::{Queue, original_grant, steering, validate_prompt};
use crate::{
    App,
    db::Db,
    error::{Error, Result},
    threads::{self, PreparedTurn, require_owner},
};
use lil_code_protocol::{Status, Thread};
use std::sync::Arc;

// Always run as the original submitting client. Reuse the ordinary turn
// checks for checkout identity, project trust, access, account and session.
pub(super) fn prepare(
    app: &App,
    db: &Db,
    thread: Thread,
    mut queue: Queue,
) -> Result<PreparedTurn> {
    require_owner(db, &thread)?;
    if thread.status.active() || app.shutdown.is_cancelled() {
        return Err(threads::busy());
    }
    let head = queue.items.first().ok_or_else(Error::missing)?;
    if head.access != thread.access {
        return Err(Error::conflict(
            "stale_queue",
            "Access changed. Remove the queued prompt and submit it again",
        ));
    }
    let grant = original_grant(db, &head.author, &thread)?;
    validate_prompt(db, &thread, &head.prompt)?;
    let entry = queue.items.remove(0);
    queue.paused = None;
    queue.save(db, &thread.thread_id)?;
    app.turns(db, &grant)
        .follow_up(thread, entry.prompt, entry.attachment_ids, entry.id)
}

// Terminal history and a safe paused checkpoint commit together. If the
// process dies before the next transaction, startup never guesses what ran.
pub(crate) fn settle(db: &Db, thread: &Thread) -> Result<bool> {
    let uncertain = steering::interrupt_pending(db, thread)?;
    let mut queue = Queue::get(db, &thread.thread_id)?;
    if queue.items.is_empty() {
        return Ok(false);
    }
    queue.paused = Some(
        match thread.status {
            Status::Completed if uncertain => "steer_interrupted",
            Status::Completed => "restart",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
            _ => "interrupted",
        }
        .into(),
    );
    queue.save(db, &thread.thread_id)?;
    Ok(thread.status == Status::Completed && !uncertain)
}

// Called under the same database lock as completion, after its commit. No
// competing mutation can insert a turn between this one and the queue head.
pub(crate) fn advance(app: &Arc<App>, db: &Db, thread: &Thread) {
    if app.shutdown.is_cancelled() {
        return;
    }
    match commit_next(app, db, thread) {
        Ok(turn) => app.launch(*turn.job),
        Err(error) => {
            // The dequeue rolled back. The paused checkpoint remains safe
            // even if storage cannot accept a more specific reason.
            if let Ok(mut queue) = Queue::get(db, &thread.thread_id) {
                queue.paused = Some(error.code.into());
                let _ = queue.save(db, &thread.thread_id);
            }
        }
    }
}

// Both explicit resume and automatic advancement prepare a turn inside
// their caller's transaction. Only a committed turn may launch a worker.
fn commit_next(app: &App, db: &Db, thread: &Thread) -> Result<PreparedTurn> {
    let tx = db.transaction()?;
    let queue = Queue::get(db, &thread.thread_id)?;
    let turn = prepare(app, db, thread.clone(), queue)?;
    tx.commit()?;
    Ok(turn)
}
