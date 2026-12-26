//! A steering request targets a single live turn. Its prompt stays private
//! until the worker acknowledges the matching delivery.

use super::{original_grant, stale_turn, validate_prompt};
use crate::{
    App, Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
    threads::{self, Scope, require_owner},
    uid,
};
use miso_agents::Delivery;
use miso_protocol::{Access, Item, Status, SteerReceipt, SteerStatus, SteerTurn, Steering, Thread};
use miso_store::kinds;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

const STEER: kinds::Local<Instruction> = kinds::Local::new(kinds::private::STEER);

#[derive(Serialize, Deserialize)]
struct Instruction {
    state: Steering,
    author: String,
    access: Access,
    prompt: Option<String>,
}

pub(super) fn latest(db: &Db, thread_id: &str) -> Result<Option<Steering>> {
    Ok(Instruction::load(db, thread_id)?.map(|instruction| instruction.state))
}

// A completed worker may have received input without acknowledging it.
// Fence by turn ID before changing the mailbox or pausing the queue.
pub(super) fn interrupt_pending(db: &Db, thread: &Thread) -> Result<bool> {
    if let Some(mut instruction) = Instruction::load(db, &thread.thread_id)?
        && instruction.state.turn_id == thread.turn_id
        && instruction.pending()
    {
        instruction.end(db, &thread.thread_id, SteerStatus::Interrupted)?;
        return Ok(true);
    }
    Ok(false)
}

impl Scope<'_> {
    pub(crate) fn steer(&self, input: SteerTurn) -> Result<Pending<SteerReceipt>> {
        let thread = self.queue_thread(&input.thread_id)?;
        if thread.turn_id != input.turn_id || thread.status != Status::Running {
            return Err(stale_turn());
        }
        if !matches!(thread.agent.as_str(), "fake" | "codex") {
            return Err(Error::conflict(
                "steer_unsupported",
                "This agent does not support steering. Use queue.add for a follow-up",
            ));
        }
        validate_prompt(self.db, &thread, &input.prompt)?;
        if Instruction::load(self.db, &thread.thread_id)?
            .is_some_and(|instruction| instruction.pending())
        {
            return Err(threads::busy());
        }
        let steer_id = uid();
        let instruction = Instruction {
            state: Steering {
                steer_id: steer_id.clone(),
                turn_id: thread.turn_id.clone(),
                status: SteerStatus::Pending,
            },
            author: self.grant.client_id.clone(),
            access: thread.access,
            prompt: Some(input.prompt),
        };
        instruction.save(self.db, &thread.thread_id)?;
        let change = Change::thread(&thread);
        Ok(Pending::new(SteerReceipt {
            thread_id: thread.thread_id,
            turn_id: thread.turn_id,
            steer_id,
        })
        .notify(change))
    }
}

impl Instruction {
    fn load(db: &Db, thread_id: &str) -> Result<Option<Self>> {
        db.local(STEER, thread_id)
    }

    fn save(&self, db: &Db, thread_id: &str) -> Result<()> {
        db.remember(STEER, thread_id, self)
    }

    fn pending(&self) -> bool {
        matches!(
            self.state.status,
            SteerStatus::Pending | SteerStatus::Sending
        )
    }

    fn end(&mut self, db: &Db, thread_id: &str, status: SteerStatus) -> Result<()> {
        self.state.status = status;
        self.prompt = None;
        self.save(db, thread_id)
    }
}

// Incoming steering requests target just this worker's public turn. The
// provider-specific ID is bound later, inside the live adapter only.
pub(crate) struct Inbox {
    app: Arc<App>,
    thread_id: String,
    turn_id: String,
    project_id: Option<String>,
    access: Access,
    changes: broadcast::Receiver<Change>,
    inspect: bool,
}

impl Inbox {
    pub(crate) fn new(app: &Arc<App>, thread: &Thread) -> Self {
        Self {
            app: app.clone(),
            project_id: thread.project_id.clone(),
            access: thread.access,
            thread_id: thread.thread_id.clone(),
            turn_id: thread.turn_id.clone(),
            changes: app.bus.subscribe(),
            inspect: true,
        }
    }

    pub(crate) async fn next(&mut self) -> anyhow::Result<Delivery> {
        loop {
            if self.inspect {
                self.inspect = false;
                if let Some(value) = self
                    .claim()
                    .map_err(|_| anyhow::anyhow!("Steering unavailable"))?
                {
                    return Ok(value);
                }
            }
            match Change::recv_non_text(&mut self.changes).await {
                Ok(Change::Project(id)) if self.project_id.as_ref() != Some(&id) => continue,
                Ok(Change::Thread { project, .. }) if self.project_id != project => continue,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => self.inspect = true,
                Err(broadcast::error::RecvError::Closed) => anyhow::bail!("Steering unavailable"),
            }
        }
    }

    fn claim(&self) -> Result<Option<Delivery>> {
        let db = self.app.lock()?;
        let Some(mut instruction) = Instruction::load(&db, &self.thread_id)? else {
            return Ok(None);
        };
        if instruction.state.turn_id != self.turn_id
            || instruction.state.status != SteerStatus::Pending
        {
            return Ok(None);
        }
        let thread: Thread = db.get(kinds::THREAD, &self.thread_id)?;
        if thread.turn_id != self.turn_id
            || thread.status != Status::Running
            || self.app.shutdown.is_cancelled()
        {
            return Ok(None);
        }
        require_owner(&db, &thread)?;
        let prompt = instruction.prompt.take().ok_or_else(Error::internal)?;
        if thread.project_id != self.project_id
            || thread.access != self.access
            || instruction.access != thread.access
            || original_grant(&db, &instruction.author, &thread).is_err()
            || validate_prompt(&db, &thread, &prompt).is_err()
        {
            instruction.end(&db, &thread.thread_id, SteerStatus::Rejected)?;
            self.app.notify(Change::thread(&thread));
            return Ok(None);
        }
        instruction.state.status = SteerStatus::Sending;
        instruction.save(&db, &thread.thread_id)?;
        self.app.notify(Change::thread(&thread));
        Ok(Some(Delivery {
            id: instruction.state.steer_id,
            prompt,
        }))
    }
}

pub(crate) fn resolve(
    db: &Db,
    thread: &Thread,
    id: &str,
    prompt: Option<String>,
    position: u64,
) -> Result<()> {
    let mut instruction = Instruction::load(db, &thread.thread_id)?.ok_or_else(stale_turn)?;
    if instruction.state.turn_id != thread.turn_id
        || instruction.access != thread.access
        || instruction.state.steer_id != id
        || instruction.state.status != SteerStatus::Sending
    {
        return Err(stale_turn());
    }
    let status = if let Some(prompt) = prompt {
        let item = Item {
            thread_id: thread.thread_id.clone(),
            turn_id: thread.turn_id.clone(),
            owner_id: thread.owner_id.clone(),
            item_id: id.to_owned(),
            position,
            role: "user".into(),
            text: prompt,
            attachments: vec![],
        };
        db.put(kinds::ITEM, id, &item)?;
        SteerStatus::Applied
    } else {
        SteerStatus::Rejected
    };
    instruction.end(db, &thread.thread_id, status)
}
