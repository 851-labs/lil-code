//! Execution ownership lives in the signed thread. Only its owner can
//! change live status, consume an approval or cancel a worker.

pub(crate) mod attachments;
mod authorize;
pub(crate) mod delegation;
mod history;
pub(crate) mod imports;
pub(crate) mod interaction;
mod location;
pub(crate) mod queue;
mod sidebar;
mod start;
mod views;

pub(crate) use start::{PreparedTurn, Turns};
pub(crate) use views::review;

use crate::{
    Change,
    commit::{Effect, Pending},
    db::Db,
    error::{Error, Result},
    now,
};
use miso_protocol::{Ack, Approval, Cancel, Decision, Grant, Respond, Status, Thread, Turn};
use miso_store::kinds;

/// Access to the current transaction under an authenticated client's grant.
/// The grant may belong to a queued prompt's author or an unattended task.
#[derive(Clone, Copy)]
pub(crate) struct Scope<'a> {
    pub(crate) db: &'a Db,
    pub(crate) grant: &'a Grant,
}

pub(crate) fn busy() -> Error {
    Error::conflict("busy", "A turn or another writer is already active")
}

pub(crate) fn stale() -> Error {
    Error::conflict("stale_approval", "The decision is no longer pending")
}

/// Both thread.read and direct peers see the same currently answerable action.
pub(crate) fn pending(db: &Db, thread: &Thread) -> Result<Option<Approval>> {
    if thread.owner_id != db.id() || thread.status != Status::Waiting {
        return Ok(None);
    }
    Ok(db
        .read_local(kinds::APPROVAL, &thread.turn_id)?
        .filter(|action| {
            action.thread_id == thread.thread_id
                && action.turn_id == thread.turn_id
                && action.expires_at > now()
        }))
}

pub(crate) fn recover(db: &Db) -> Result<()> {
    let tx = db.transaction()?;
    for mut thread in db.list(kinds::THREAD)? {
        if thread.owner_id != db.id() || !thread.status.active() {
            continue;
        }
        let mut turn: Turn = db.read(kinds::TURN, &thread.turn_id)?;
        turn.error = Some("worker_lost".into());
        set_status(db, &mut thread, &mut turn, Status::Interrupted)?;
        queue::settle(db, &thread)?;
    }
    db.clear_all_prompts()?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn set_status(
    db: &Db,
    thread: &mut Thread,
    turn: &mut Turn,
    status: Status,
) -> Result<()> {
    if turn.turn_id != thread.turn_id
        || turn.owner_id != db.id()
        || turn.thread_id != thread.thread_id
    {
        return Err(Error::conflict("stale_turn", "Turn is no longer current"));
    }
    if !status.active() {
        interaction::finish(db, turn)?;
    }
    turn.status = status;
    thread.status = status;
    thread.updated_at = now();
    db.write(kinds::TURN, &turn.turn_id, turn)?;
    db.write(kinds::THREAD, &thread.thread_id, thread)?;
    Ok(())
}

pub(crate) fn require_owner(db: &Db, thread: &Thread) -> Result<()> {
    if db.id() == thread.owner_id {
        return Ok(());
    }
    Err(Error::conflict(
        "wrong_owner",
        "Send execution commands to the thread's owner device",
    ))
}

pub(crate) fn check_prompt(s: &str) -> Result<()> {
    if s.trim().is_empty() || s.len() > 128 * 1024 {
        return Err(Error::invalid("Prompt must contain 1 to 131072 bytes"));
    }
    Ok(())
}

pub(crate) fn ensure_idle(db: &Db, project: &str) -> Result<()> {
    if db.list(kinds::THREAD)?.iter().any(|t| {
        t.owner_id == db.id() && t.project_id.as_deref() == Some(project) && t.status.active()
    }) {
        return Err(busy());
    }
    Ok(())
}

impl Scope<'_> {
    pub(crate) fn cancel(&self, input: Cancel) -> Result<Pending<Ack>> {
        let thread = self.thread(&input.thread_id)?;
        require_owner(self.db, &thread)?;
        if thread.turn_id != input.turn_id || !thread.status.active() {
            return Err(Error::conflict("stale_turn", "Turn has already ended"));
        }
        let mut targets = delegation::active_children(self.db, &thread)?;
        let change = Change::thread(&thread);
        targets.push(thread);
        let mut ids = Vec::with_capacity(targets.len());
        for mut target in targets {
            let mut turn = self.db.read(kinds::TURN, &target.turn_id)?;
            set_status(self.db, &mut target, &mut turn, Status::Stopping)?;
            self.db.clear_prompts(&target.turn_id)?;
            ids.push(target.turn_id);
        }
        Ok(Pending::new(Ack { ok: true })
            .notify(change)
            .defer(Effect::Cancel(ids)))
    }

    pub(crate) fn answer(&self, input: Respond) -> Result<Pending<Ack>> {
        let mut thread = self.thread(&input.thread_id)?;
        require_owner(self.db, &thread)?;
        if !self.grant.allows("pairedRun")
            && self
                .db
                .read_local(kinds::NATIVE_SESSION, &thread.thread_id)?
                .unwrap_or(false)
        {
            return Err(Error::forbidden());
        }
        pending(self.db, &thread)?
            .filter(|a| a.turn_id == input.turn_id && a.approval_id == input.approval_id)
            .ok_or_else(stale)?;
        let mut turn = self.db.read(kinds::TURN, &input.turn_id)?;
        self.db.remove_local(kinds::APPROVAL, &input.turn_id)?;
        self.db.write_local(
            kinds::DECISION,
            &input.turn_id,
            &(
                input.approval_id,
                matches!(input.decision, Decision::AllowOnce),
            ),
        )?;
        set_status(self.db, &mut thread, &mut turn, Status::Running)?;
        Ok(Pending::new(Ack { ok: true }).notify(Change::thread(&thread)))
    }
}
