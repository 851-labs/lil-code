//! Execution ownership lives in the signed thread. Only its owner can
//! change live status, consume an approval or cancel a worker.

mod authorize;
mod location;
mod start;
mod views;

use crate::{
    Change,
    api::{Call, Effect},
    db::Db,
    error::{Error, Result},
};
use lil_code_protocol::{Ack, Approval, Cancel, Decision, Respond, Status, Thread, Turn};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn busy() -> Error {
    Error::conflict("busy", "A turn or another writer is already active")
}

pub fn stale() -> Error {
    Error::conflict("stale_approval", "The decision is no longer pending")
}

/// Both thread.read and direct peers see the same currently answerable action.
pub(crate) fn pending(db: &Db, thread: &Thread) -> Result<Option<Approval>> {
    if thread.owner_id != db.id() || thread.status != Status::Waiting {
        return Ok(None);
    }
    Ok(db
        .local::<Approval>("approval", &thread.turn_id)?
        .filter(|action| {
            action.thread_id == thread.thread_id
                && action.turn_id == thread.turn_id
                && action.expires_at > now()
        }))
}

pub(crate) fn absent() -> Error {
    Error::conflict(
        "checkout_unavailable",
        "Restore or bind the project directory first",
    )
}

pub fn recover(db: &Db) -> Result<()> {
    let tx = db.conn.unchecked_transaction()?;
    for mut thread in db.list::<Thread>("thread")? {
        if thread.owner_id != db.id() || !thread.status.active() {
            continue;
        }
        let mut turn: Turn = db.get("turn", &thread.turn_id)?;
        turn.error = Some("worker_lost".into());
        set_status(db, &mut thread, &mut turn, Status::Interrupted)?;
        crate::queue::settle(db, &thread)?;
    }
    db.clear_all_prompts()?;
    tx.commit()?;
    Ok(())
}

pub fn set_status(db: &Db, thread: &mut Thread, turn: &mut Turn, status: Status) -> Result<()> {
    if turn.turn_id != thread.turn_id
        || turn.owner_id != db.id()
        || turn.thread_id != thread.thread_id
    {
        return Err(Error::conflict("stale_turn", "Turn is no longer current"));
    }
    if !status.active() {
        crate::interaction::finish(db, turn)?;
    }
    turn.status = status;
    thread.status = status;
    thread.updated_at = now();
    db.put("turn", &turn.turn_id, turn)?;
    db.put("thread", &thread.thread_id, thread)?;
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

// Path strings do not identify directories on case-insensitive volumes.
// Keep the actual directory identity device-local and recheck it before use.
pub(crate) fn identity(p: &Path) -> Result<(u64, u64)> {
    let meta = p.symlink_metadata().map_err(|_| absent())?;
    if !meta.is_dir() {
        return Err(absent());
    }
    Ok((meta.dev(), meta.ino()))
}

pub(crate) fn directory(raw: &str) -> Result<PathBuf> {
    let p = Path::new(raw);
    if !p.is_dir() || p.canonicalize().ok().as_deref() != Some(p) {
        return Err(absent());
    }
    Ok(p.to_path_buf())
}

pub fn ensure_idle(db: &Db, project: &str) -> Result<()> {
    if db
        .list::<Thread>("thread")?
        .iter()
        .any(|t| t.owner_id == db.id() && t.project_id == project && t.status.active())
    {
        return Err(busy());
    }
    Ok(())
}

impl Call<'_> {
    pub(crate) fn cancel(&mut self, input: Cancel) -> Result<Ack> {
        let thread = self.thread(&input.thread_id)?;
        require_owner(self.db, &thread)?;
        if thread.turn_id != input.turn_id || !thread.status.active() {
            return Err(Error::conflict("stale_turn", "Turn has already ended"));
        }
        let mut targets = crate::delegation::active_children(self.db, &thread)?;
        self.changed = Some(Change::Project(thread.project_id.clone()));
        targets.push(thread);
        let mut ids = Vec::with_capacity(targets.len());
        for mut target in targets {
            let mut turn = self.db.get::<Turn>("turn", &target.turn_id)?;
            set_status(self.db, &mut target, &mut turn, Status::Stopping)?;
            self.db.clear_prompts(&target.turn_id)?;
            ids.push(target.turn_id);
        }
        self.effect = Some(Effect::Cancel(ids));
        Ok(Ack { ok: true })
    }

    pub(crate) fn answer(&mut self, input: Respond) -> Result<Ack> {
        let mut thread = self.thread(&input.thread_id)?;
        require_owner(self.db, &thread)?;
        pending(self.db, &thread)?
            .filter(|a| a.turn_id == input.turn_id && a.approval_id == input.approval_id)
            .ok_or_else(stale)?;
        let mut turn = self.db.get::<Turn>("turn", &input.turn_id)?;
        self.db.forget("approval", &input.turn_id)?;
        self.db.remember(
            "decision",
            &input.turn_id,
            &(
                input.approval_id,
                matches!(input.decision, Decision::AllowOnce),
            ),
        )?;
        set_status(self.db, &mut thread, &mut turn, Status::Running)?;
        self.changed = Some(Change::Project(thread.project_id));
        Ok(Ack { ok: true })
    }
}
