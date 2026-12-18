//! Attempt one due slot per tick. The generation invalidates old loops when
//! a profile disables and quickly re-enables timers.
use super::{Occurrence, StoredTask, enabled, storage};
use crate::{
    App, Change,
    db::Db,
    error::{Error, Result},
    threads::now,
};
use lil_code_protocol::{TaskInfo, TaskRepeat, TaskTrigger};
use std::{sync::Arc, time::Duration};

const MAX_TIME: u64 = (1 << 53) - 1;
const TICK: Duration = Duration::from_millis(500);

pub(super) fn check_schedule(due: u64, repeat: Option<&TaskRepeat>) -> Result<()> {
    if !(1..=MAX_TIME).contains(&due) {
        return Err(Error::invalid("Expected positive Unix milliseconds"));
    }
    if let Some(r) = repeat
        && (!(60..=31_536_000).contains(&r.interval_seconds)
            || !(2..=1000).contains(&r.max_runs)
            || due + r.interval_seconds * 1000 * (r.max_runs - 1) > MAX_TIME)
    {
        return Err(Error::invalid(
            "Choose a 60 second to one year interval and 2 to 1000 total runs",
        ));
    }
    Ok(())
}

/// Return the most recent elapsed slot and advance the original cadence.
/// A blocked attempt still consumes one run. Missed intervals never pile up.
fn advance(task: &mut TaskInfo, at: u64) -> Result<u64> {
    let TaskTrigger::Schedule { repeat, .. } = &task.trigger else {
        return Err(Error::internal());
    };
    let next = task
        .next_due_at
        .filter(|n| *n <= at && !task.paused)
        .ok_or_else(Error::internal)?;
    let Some(repeat) = repeat else {
        task.next_due_at = None;
        return Ok(next);
    };
    let interval = repeat.interval_seconds * 1000;
    let due = next + (at - next) / interval * interval;
    task.next_due_at = (task.run_count + 1 < repeat.max_runs).then_some(due + interval);
    Ok(due)
}

impl App {
    pub(crate) fn start_scheduler(self: &Arc<Self>, generation: String) {
        let weak = Arc::downgrade(self);
        let stop = self.shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(TICK) => {}
                }
                let Some(app) = weak.upgrade() else { break };
                let id = generation.clone();
                // Keep synchronous SQLite and checkout checks off the async pool.
                match tokio::task::spawn_blocking(move || app.tick(&id, now())).await {
                    Ok(Ok(false)) | Err(_) => break,
                    // Transient storage failures can be retried next tick.
                    Ok(Ok(true)) | Ok(Err(_)) => {}
                }
            }
        });
    }

    /// False permanently retires this generation.
    pub(super) fn tick(self: &Arc<Self>, generation: &str, at: u64) -> Result<bool> {
        let db = self.lock()?;
        if self.shutdown.is_cancelled() || enabled(&db)?.as_deref() != Some(generation) {
            return Ok(false);
        }
        if let Some(id) = storage::next_due_id(&db, at.min(MAX_TIME) as i64)? {
            dispatch(self, &db, &id, at)?;
        }
        Ok(true)
    }
}

fn dispatch(app: &Arc<App>, db: &Db, id: &str, at: u64) -> Result<()> {
    let mut task = StoredTask::get(db, id)?;
    let due = advance(&mut task.info, at)?;
    let mut tx = db.conn.unchecked_transaction()?;
    let launch = task.prepare(app, db);
    if launch.is_err() {
        // Discard any partial thread preparation. Only the blocked attempt
        // and the advanced schedule belong in the replacement transaction.
        tx.rollback()?;
        tx = db.conn.unchecked_transaction()?;
    }
    storage::reserve_slot(db, id, due, task.info.run_count + 1)?;
    let outcome = launch.as_ref().map(|run| &run.receipt);
    task.record(db, at, Occurrence::Scheduled(due), outcome)?;
    tx.commit()?;

    if let Ok(run) = launch {
        run.effect.run(app);
    }
    app.notify(Change::Project(task.info.project_id));
    Ok(())
}
