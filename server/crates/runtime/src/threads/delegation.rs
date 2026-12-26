//! Explicit, single-turn children. The links and execution authority live
//! only on the owner. Child transcripts remain ordinary signed thread data.
use crate::{
    App, Change,
    commit::Pending,
    db::Db,
    error::{Error, Result},
    threads::require_owner,
};
use miso_protocol::{
    Access, Ack, Cancel, CancelSubagent, ListSubagents, Location, Receipt, StartSubagent,
    StartThread, Status, SubagentOutcome, Subagents, Thread, Turn, WaitSubagents,
};
use miso_store::kinds;
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::time::{Instant, timeout_at};

const LIMIT: usize = 4;
const RESULT_BYTES: usize = 8192;
const DEFAULT_WAIT: u64 = 10_000;
const MAX_WAIT: u64 = 30_000;

pub(crate) fn is_child(db: &Db, id: &str) -> Result<bool> {
    Ok(db.read_local(kinds::SUBAGENT, id)?.is_some())
}

pub(crate) fn single_turn() -> Error {
    Error::conflict("single_turn", "A delegated thread accepts one turn")
}

fn links(db: &Db, turn: &str) -> Result<Vec<Receipt>> {
    Ok(db.read_local(kinds::SUBAGENTS, turn)?.unwrap_or_default())
}

fn child_access(parent: &Thread) -> Access {
    match parent.access {
        Access::None => Access::None,
        Access::Read | Access::Edit => Access::Read,
    }
}

// Called before begin, inside the same mutation as the prompt and receipt.
// Any failed grant, account or checkout check rolls back the reservation.
pub(crate) fn attach(db: &Db, parent: &Thread, child: &Thread) -> Result<()> {
    if child.owner_id != parent.owner_id
        || child.project_id != parent.project_id
        || child.account_id != parent.account_id
        || child.agent != parent.agent
        || child.model != parent.model
        || child.effort != parent.effort
        || child.access != child_access(parent)
    {
        return Err(Error::forbidden());
    }
    let mut children = links(db, &parent.turn_id)?;
    if children.len() >= LIMIT {
        return Err(Error::conflict(
            "delegation_limit",
            "A parent turn can start at most four children",
        ));
    }
    children.push(Receipt {
        thread_id: child.thread_id.clone(),
        turn_id: child.turn_id.clone(),
    });
    db.write_local(kinds::SUBAGENTS, &parent.turn_id, &children)?;
    db.write_local(
        kinds::SUBAGENT,
        &child.thread_id,
        &ListSubagents {
            parent_thread_id: parent.thread_id.clone(),
            parent_turn_id: parent.turn_id.clone(),
        },
    )?;
    if child.access == Access::None {
        // A downgraded parent can retain a worktree for a future turn. A
        // single-turn child with no project access must never pin it.
        if db.read_local(kinds::NATIVE_SESSION, &parent.thread_id)? == Some(true) {
            db.write_local(kinds::NATIVE_SESSION, &child.thread_id, &true)?;
        }
        return Ok(());
    }
    db.inherit_checkout(&parent.thread_id, &child.thread_id)
}

fn children(db: &Db, parent: &Thread, turn_id: &str) -> Result<Vec<Thread>> {
    links(db, turn_id)?
        .into_iter()
        .map(|link| {
            let child: Thread = db.read(kinds::THREAD, &link.thread_id)?;
            let target: ListSubagents = db
                .read_local(kinds::SUBAGENT, &link.thread_id)?
                .ok_or_else(Error::missing)?;
            if child.owner_id != parent.owner_id
                || child.project_id != parent.project_id
                || child.thread_id != link.thread_id
                || child.turn_id != link.turn_id
                || target.parent_thread_id != parent.thread_id
                || target.parent_turn_id != turn_id
            {
                return Err(Error::missing());
            }
            Ok(child)
        })
        .collect()
}

pub(crate) fn active_children(db: &Db, parent: &Thread) -> Result<Vec<Thread>> {
    Ok(children(db, parent, &parent.turn_id)?
        .into_iter()
        .filter(|child| child.status.active())
        .collect())
}

impl super::Scope<'_> {
    fn parent(&self, thread_id: &str, turn_id: &str) -> Result<Thread> {
        let parent = self.thread(thread_id)?;
        require_owner(self.db, &parent)?;
        if is_child(self.db, thread_id)? {
            return Err(Error::conflict(
                "delegation_depth",
                "A delegated child cannot delegate",
            ));
        }
        let turn: Turn = self.db.read(kinds::TURN, turn_id)?;
        if turn.owner_id != parent.owner_id
            || turn.thread_id != thread_id
            || turn.turn_id != turn_id
            || (parent.turn_id == turn_id && turn.access != parent.access)
        {
            return Err(Error::missing());
        }
        Ok(parent)
    }

    pub(crate) fn cancel_subagent(&self, p: CancelSubagent) -> Result<Pending<Ack>> {
        let parent = self.parent(&p.parent_thread_id, &p.parent_turn_id)?;
        if !children(self.db, &parent, &p.parent_turn_id)?
            .iter()
            .any(|child| child.thread_id == p.thread_id && child.turn_id == p.turn_id)
        {
            return Err(Error::missing());
        }
        self.cancel(Cancel {
            request_id: p.request_id,
            thread_id: p.thread_id,
            turn_id: p.turn_id,
        })
    }

    pub(crate) fn list_subagents(&self, p: ListSubagents) -> Result<Subagents> {
        let parent = self.parent(&p.parent_thread_id, &p.parent_turn_id)?;
        let children = children(self.db, &parent, &p.parent_turn_id)?
            .into_iter()
            .map(|thread| outcome(self.db, thread))
            .collect::<Result<Vec<_>>>()?;
        Ok(Subagents {
            project_id: parent.project_id,
            parent_thread_id: p.parent_thread_id,
            parent_turn_id: p.parent_turn_id,
            limit: LIMIT,
            complete: children.iter().all(|c| !c.status.active()),
            children,
        })
    }

    pub(crate) fn wait_subagents(&self, p: WaitSubagents) -> Result<Subagents> {
        if p.timeout_ms.is_some_and(|ms| !(1..=MAX_WAIT).contains(&ms)) {
            return Err(Error::invalid(
                "Choose a timeout of 1 to 30000 milliseconds",
            ));
        }
        self.list_subagents(ListSubagents {
            parent_thread_id: p.parent_thread_id,
            parent_turn_id: p.parent_turn_id,
        })
    }
}

fn outcome(db: &Db, child: Thread) -> Result<SubagentOutcome> {
    let turn: Turn = db.read(kinds::TURN, &child.turn_id)?;
    if turn.thread_id != child.thread_id
        || turn.owner_id != child.owner_id
        || turn.turn_id != child.turn_id
    {
        return Err(Error::missing());
    }
    let (result, truncated) = if turn.status.active() {
        (None, false)
    } else {
        let (text, truncated) = db.assistant_text(&child, RESULT_BYTES)?;
        (Some(text), truncated)
    };
    Ok(SubagentOutcome {
        thread_id: child.thread_id,
        turn_id: child.turn_id,
        status: turn.status,
        error: turn.error,
        result,
        truncated,
    })
}

impl super::Turns<'_> {
    pub(crate) fn start_subagent(&self, p: StartSubagent) -> Result<Pending<Receipt>> {
        let parent = self.scope.parent(&p.parent_thread_id, &p.parent_turn_id)?;
        if parent.turn_id != p.parent_turn_id || parent.status != Status::Running {
            return Err(Error::conflict(
                "stale_turn",
                "Select the current running parent turn",
            ));
        }
        if parent.agent != p.agent {
            return Err(Error::forbidden());
        }
        // Explicit provider selection avoids selecting a different account
        // or model from shared defaults that changed during the parent turn.
        let turn = self.start_scoped(
            StartThread {
                request_id: p.request_id,
                project_id: parent.project_id.clone(),
                agent: Some(p.agent),
                account_id: parent.account_id.clone(),
                model: parent.model.clone(),
                effort: parent.effort,
                attachment_ids: vec![],
                location: if parent.access == Access::None {
                    Location::Local
                } else {
                    parent.location.clone()
                },
                access: child_access(&parent),
                prompt: p.prompt,
            },
            Some(&parent),
        )?;
        Ok(turn.pending())
    }
}

impl App {
    // Subscribe before the first snapshot to avoid missing a terminal change.
    // A waiting HTTP request holds neither the SQLite lock nor a blocking pool
    // thread. Re-enter normal dispatch on each wake and timeout to check grants.
    pub(crate) async fn wait_for_subagents(
        self: &Arc<Self>,
        hash: [u8; 32],
        input: Value,
    ) -> Result<Value> {
        let ms = input["timeoutMs"]
            .as_u64()
            .unwrap_or(DEFAULT_WAIT)
            .min(MAX_WAIT);
        let deadline = Instant::now() + Duration::from_millis(ms);
        let mut events = self.bus.subscribe();
        loop {
            let app = self.clone();
            let request = input.clone();
            let snapshot =
                tokio::task::spawn_blocking(move || app.execute(hash, "subagent.wait", request))
                    .await
                    .map_err(|_| Error::internal())??;
            if snapshot["complete"] == true || Instant::now() >= deadline {
                return Ok(snapshot);
            }
            let next = async {
                loop {
                    match events.recv().await {
                        Ok(Change::Project(id)) if snapshot["projectId"] != id => continue,
                        Ok(Change::Thread { project, .. })
                            if snapshot["projectId"].as_str() != project.as_deref() =>
                        {
                            continue;
                        }
                        Ok(Change::Refresh | Change::Sidebar) => continue,
                        _ => break,
                    }
                }
            };
            tokio::select! {
                _ = self.shutdown.cancelled() => {
                    return Err(Error::conflict("stopping", "Server is stopping"));
                }
                _ = timeout_at(deadline, next) => {}
            }
        }
    }
}
