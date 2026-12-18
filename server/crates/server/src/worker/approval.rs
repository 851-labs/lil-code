//! One-shot approvals. Subscribe before publishing a request and consume a
//! matching decision only while the same turn is running and unexpired.

use super::{Interrupted, Sink};
use crate::{
    threads::{now, set_status, stale},
    uid,
};
use anyhow::{Result, ensure};
use lil_code_protocol::{Approval, Status};
use serde_json::Value;
use std::time::Duration;
use tokio::time::timeout;

const MAX_ACTION_BYTES: usize = 128 * 1024;
const WAIT_MS: u64 = 300_000;

impl Sink {
    pub(super) async fn approve(self, action: Value) -> Result<bool> {
        ensure!(
            serde_json::to_vec(&action)?.len() <= MAX_ACTION_BYTES,
            "Oversized action"
        );
        let mut events = self.app.bus.subscribe();
        let pending = Pending::request(self, action)?;
        let poll = async {
            loop {
                // A notification only prompts a fresh read. Even lagged
                // subscribers can consume a decision that was committed.
                let _ = events.recv().await;
                if now() >= pending.expires_at {
                    return Ok(false);
                }
                if let Some(allow) = pending.take_decision()? {
                    return Ok(allow);
                }
            }
        };
        timeout(Duration::from_millis(WAIT_MS), poll)
            .await
            .unwrap_or(Ok(false))
    }
}

/// Dropping a provider's request withdraws both the prompt and any unconsumed
/// answer. Never remove a newer approval or restore a stopping turn.
struct Pending {
    sink: Sink,
    id: String,
    expires_at: u64,
}

impl Pending {
    fn request(sink: Sink, action: Value) -> Result<Self> {
        let id = uid();
        let expires_at = now() + WAIT_MS;
        sink.change(|db, thread, turn| {
            if thread.status != Status::Running {
                return Err(stale());
            }
            let approval = Approval {
                thread_id: thread.thread_id.clone(),
                turn_id: thread.turn_id.clone(),
                approval_id: id.clone(),
                agent: thread.agent.clone(),
                cwd: sink.folder.display().to_string(),
                action,
                scope: "once".into(),
                choices: vec!["allowOnce".into(), "deny".into()],
                expires_at,
            };
            db.remember("approval", &thread.turn_id, &approval)?;
            set_status(db, thread, turn, Status::Waiting)
        })
        .map_err(|_| Interrupted)?;
        Ok(Self {
            sink,
            id,
            expires_at,
        })
    }

    fn take_decision(&self) -> Result<Option<bool>> {
        let db = self.sink.app.lock().map_err(|_| Interrupted)?;
        let (thread, _) = self.sink.current(&db).map_err(|_| Interrupted)?;
        match thread.status {
            Status::Waiting => return Ok(None),
            Status::Running => {}
            _ => return Err(Interrupted.into()),
        }
        let (id, allow) = db
            .local::<(String, bool)>("decision", &thread.turn_id)
            .map_err(|_| Interrupted)?
            .ok_or(Interrupted)?;
        if id != self.id {
            return Err(Interrupted.into());
        }
        db.conn.execute(
            "DELETE FROM private WHERE kind='decision' AND id=?",
            [&thread.turn_id],
        )?;
        Ok(Some(allow && now() < self.expires_at))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let _ = self.sink.change(|db, thread, turn| {
            if db
                .local::<(String, bool)>("decision", &thread.turn_id)?
                .is_some_and(|(id, _)| id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='decision' AND id=?",
                    [&thread.turn_id],
                )?;
            }
            if thread.status == Status::Waiting
                && db
                    .local::<Approval>("approval", &thread.turn_id)?
                    .is_some_and(|a| a.approval_id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='approval' AND id=?",
                    [&thread.turn_id],
                )?;
                set_status(db, thread, turn, Status::Running)?;
            }
            Ok(())
        });
    }
}
