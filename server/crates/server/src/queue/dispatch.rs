//! Completion first saves a paused checkpoint. Dispatch then claims the
//! head and writes its turn in a second transaction under the same lock.

use super::{Queue, original_grant, steering, validate_prompt};
use crate::{
    App,
    api::{Call, Effect},
    db::Db,
    error::{Error, Result},
    threads::{self, require_owner},
};
use lil_code_protocol::{Receipt, Status, Thread};
use std::sync::Arc;

// Always run as the original submitting client. Reuse the ordinary turn
// checks for checkout identity, project trust, access, account and session.
pub(super) fn prepare(
    app: &Arc<App>,
    db: &Db,
    thread: Thread,
    mut queue: Queue,
) -> Result<(Receipt, Effect)> {
    require_owner(db, &thread)?;
    if thread.status.active() || app.shutdown.is_cancelled() {
        return Err(threads::busy());
    }
    let head = queue.items.first().ok_or_else(Error::missing)?;
    let grant = original_grant(db, &head.author, &thread)?;
    validate_prompt(db, &thread, &head.prompt)?;
    let entry = queue.items.remove(0);
    queue.paused = None;
    queue.save(db, &thread.thread_id)?;
    let mut call = Call::new(app, db, &grant);
    let receipt = call.follow_up(thread, entry.prompt, entry.attachment_ids, entry.id)?;
    Ok((receipt, call.effect.ok_or_else(Error::internal)?))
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
        Ok(effect) => effect.run(app),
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
fn commit_next(app: &Arc<App>, db: &Db, thread: &Thread) -> Result<Effect> {
    let tx = db.conn.unchecked_transaction()?;
    let queue = Queue::get(db, &thread.thread_id)?;
    let (_, effect) = prepare(app, db, thread.clone(), queue)?;
    tx.commit()?;
    Ok(effect)
}
