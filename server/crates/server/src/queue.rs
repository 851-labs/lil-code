//! An unsent prompt is local to the execution owner. The encrypted private
//! row contains its author ID, never a bearer token or a copy of the grant.
//! A successful dequeue and the new turn have one commit point.

use crate::{
    App, Change, accounts,
    api::{Call, owner_grant},
    db::Db,
    error::{Error, Result},
    threads::{self, Effect, check_prompt, require_owner},
    uid,
};
use lil_code_protocol::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

#[derive(Default, Serialize, Deserialize)]
struct Queue {
    items: Vec<Entry>,
    paused: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachment_ids: Vec<String>,
    author: String,
    prompt: String,
}

#[derive(Serialize, Deserialize)]
struct Instruction {
    state: Steering,
    author: String,
    prompt: Option<String>,
}

impl Queue {
    fn get(db: &Db, thread_id: &str) -> Result<Self> {
        Ok(db.local("queue", thread_id)?.unwrap_or_default())
    }

    fn save(&self, db: &Db, thread_id: &str) -> Result<()> {
        if self.items.is_empty() {
            db.conn.execute(
                "DELETE FROM private WHERE kind='queue' AND id=?",
                [thread_id],
            )?;
            return Ok(());
        }
        if self.items.len() > 32
            || self.items.iter().map(|e| e.prompt.len()).sum::<usize>() > 1024 * 1024
        {
            return Err(Error::conflict(
                "queue_full",
                "A thread can queue 32 prompts and up to 1 MiB in total",
            ));
        }
        db.remember("queue", thread_id, self)
    }

    fn index(&self, grant: &Grant, id: &str) -> Result<usize> {
        let index = self
            .items
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(Error::missing)?;
        if !grant.allows("admin") && grant.client_id != self.items[index].author {
            return Err(Error::forbidden());
        }
        Ok(index)
    }
}

fn stale_turn() -> Error {
    Error::conflict(
        "stale_turn",
        "The selected turn is no longer available for this operation",
    )
}

pub(crate) fn scope(db: &Db, grant: &Grant, thread: &Thread) -> Result<()> {
    if grant.client_id != "owner"
        && db
            .local::<bool>("nativeSession", &thread.thread_id)?
            .unwrap_or(false)
    {
        return Err(Error::forbidden());
    }
    if !grant.permits(&thread.project_id)
        || (!grant.allows("admin")
            && (thread.agent != "fake" || thread.account_id.is_some())
            && (grant.account_id.is_none() || grant.account_id != thread.account_id))
    {
        return Err(Error::forbidden());
    }
    Ok(())
}

fn original_grant(db: &Db, author: &str, thread: &Thread) -> Result<Grant> {
    let grant = if author == "owner" {
        owner_grant()
    } else {
        let hash: String = db.local("clientId", author)?.ok_or_else(Error::forbidden)?;
        db.local("client", &hash)?.ok_or_else(Error::forbidden)?
    };
    if grant.client_id != author || !grant.allows("run") {
        return Err(Error::forbidden());
    }
    scope(db, &grant, thread)?;
    Ok(grant)
}

fn author_call<'a>(app: &'a Arc<App>, db: &'a Db, grant: &'a Grant) -> Call<'a> {
    Call {
        app,
        db,
        grant,
        session: None,
        welcome: None,
        changed: None,
        effect: None,
    }
}

fn validate(db: &Db, thread: &Thread, prompt: &str) -> Result<()> {
    check_prompt(prompt)?;
    if let Some(id) = thread.account_id.as_deref() {
        if db
            .local::<bool>("nativeSession", &thread.thread_id)?
            .unwrap_or(false)
        {
            return accounts::validate_native(db, id, &thread.agent);
        }
        match accounts::credential(db, id, &thread.agent) {
            Ok(key) if prompt.contains(key.as_str()) => {
                return Err(Error::invalid("Keep the account credential out of prompts"));
            }
            Ok(_) => {}
            Err(e) if thread.agent == "fake" && e.code == "reauth_required" => {}
            Err(e) => return Err(e),
        }
    } else if thread.agent != "fake" {
        return Err(Error::forbidden());
    }
    Ok(())
}

pub(crate) fn ensure_empty(db: &Db, thread_id: &str) -> Result<()> {
    if !Queue::get(db, thread_id)?.items.is_empty() {
        return Err(Error::conflict(
            "queue_paused",
            "Resume or remove the pending prompts first",
        ));
    }
    Ok(())
}

impl Call<'_> {
    fn queue_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.thread(id)?;
        require_owner(self.db, &thread)?;
        scope(self.db, self.grant, &thread)?;
        Ok(thread)
    }

    pub(crate) fn queue_list(&self, p: QueueQuery) -> Result<QueueView> {
        let t = self.queue_thread(&p.thread_id)?;
        let queue = Queue::get(self.db, &t.thread_id)?;
        let latest: Option<Instruction> = self.db.local("steer", &t.thread_id)?;
        Ok(QueueView {
            thread_id: t.thread_id,
            turn_id: t.turn_id,
            items: queue
                .items
                .into_iter()
                .enumerate()
                .map(|(i, entry)| QueueItem {
                    queue_id: entry.id,
                    attachment_ids: entry.attachment_ids,
                    prompt: entry.prompt,
                    position: i + 1,
                })
                .collect(),
            paused_reason: queue.paused,
            steering: latest.map(|s| s.state),
        })
    }

    pub(crate) fn queue_add(&mut self, p: QueueAdd) -> Result<QueueReceipt> {
        let t = self.queue_thread(&p.thread_id)?;
        if crate::delegation::is_child(self.db, &t.thread_id)? {
            return Err(crate::delegation::single_turn());
        }
        if t.turn_id != p.turn_id || !matches!(t.status, Status::Running | Status::Waiting) {
            return Err(stale_turn());
        }
        validate(self.db, &t, &p.prompt)?;
        let mut queue = Queue::get(self.db, &t.thread_id)?;
        let id = uid();
        self.inputs(&t, p.attachment_ids.clone(), p.prompt.clone())?;
        queue.items.push(Entry {
            id: id.clone(),
            attachment_ids: p.attachment_ids,
            author: self.grant.client_id.clone(),
            prompt: p.prompt,
        });
        queue.save(self.db, &t.thread_id)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(QueueReceipt {
            thread_id: t.thread_id,
            queue_id: id,
        })
    }

    pub(crate) fn queue_update(&mut self, p: QueueUpdate) -> Result<Ack> {
        let t = self.queue_thread(&p.thread_id)?;
        let mut queue = Queue::get(self.db, &t.thread_id)?;
        let index = queue.index(self.grant, &p.queue_id)?;
        if p.prompt.is_none() && p.position.is_none() && p.attachment_ids.is_none() {
            return Err(Error::invalid(
                "Provide a prompt, attachments or a position",
            ));
        }
        if let Some(ids) = p.attachment_ids {
            // An owner may edit another client's prompt. Dispatch still
            // uses that client's grant and its own upload permissions.
            let grant = original_grant(self.db, &queue.items[index].author, &t)?;
            author_call(self.app, self.db, &grant).inputs(&t, ids.clone(), String::new())?;
            queue.items[index].attachment_ids = ids;
        }
        if let Some(prompt) = p.prompt {
            validate(self.db, &t, &prompt)?;
            queue.items[index].prompt = prompt;
        }
        if let Some(position) = p.position {
            if !(1..=queue.items.len()).contains(&position) {
                return Err(Error::invalid(
                    "Position must be between 1 and the queue length",
                ));
            }
            let entry = queue.items.remove(index);
            queue.items.insert(position - 1, entry);
        }
        queue.save(self.db, &t.thread_id)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(Ack { ok: true })
    }

    pub(crate) fn queue_remove(&mut self, p: QueueRemove) -> Result<Ack> {
        let t = self.queue_thread(&p.thread_id)?;
        let mut queue = Queue::get(self.db, &t.thread_id)?;
        let index = queue.index(self.grant, &p.queue_id)?;
        queue.items.remove(index);
        queue.save(self.db, &t.thread_id)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(Ack { ok: true })
    }

    pub(crate) fn queue_resume(&mut self, p: QueueResume) -> Result<Receipt> {
        let t = self.queue_thread(&p.thread_id)?;
        if t.turn_id != p.turn_id || t.status.active() {
            return Err(stale_turn());
        }
        let queue = Queue::get(self.db, &t.thread_id)?;
        if queue.paused.is_none() || queue.index(self.grant, &p.queue_id)? != 0 {
            return Err(Error::conflict(
                "stale_queue",
                "Refresh the paused queue before resuming",
            ));
        }
        self.changed = Some(Change::Project(t.project_id.clone()));
        let (receipt, effect) = dispatch(self.app, self.db, t, queue)?;
        self.effect = Some(effect);
        Ok(receipt)
    }

    pub(crate) fn steer(&mut self, p: SteerTurn) -> Result<SteerReceipt> {
        let t = self.queue_thread(&p.thread_id)?;
        if t.turn_id != p.turn_id || t.status != Status::Running {
            return Err(stale_turn());
        }
        if !matches!(t.agent.as_str(), "fake" | "codex") {
            return Err(Error::conflict(
                "steer_unsupported",
                "This agent does not support steering. Use queue.add for a follow-up",
            ));
        }
        validate(self.db, &t, &p.prompt)?;
        if self
            .db
            .local::<Instruction>("steer", &t.thread_id)?
            .is_some_and(|s| s.pending())
        {
            return Err(threads::busy());
        }
        let steer_id = uid();
        let instruction = Instruction {
            state: Steering {
                steer_id: steer_id.clone(),
                turn_id: t.turn_id.clone(),
                status: SteerStatus::Pending,
            },
            author: self.grant.client_id.clone(),
            prompt: Some(p.prompt),
        };
        self.db.remember("steer", &t.thread_id, &instruction)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(SteerReceipt {
            thread_id: t.thread_id,
            turn_id: t.turn_id,
            steer_id,
        })
    }
}

// Always run as the original submitting client. Reuse the ordinary turn
// checks for checkout identity, project trust, access, account and session.
fn dispatch(app: &Arc<App>, db: &Db, t: Thread, mut queue: Queue) -> Result<(Receipt, Effect)> {
    require_owner(db, &t)?;
    if t.status.active() || app.shutdown.is_cancelled() {
        return Err(threads::busy());
    }
    let head = queue.items.first().ok_or_else(Error::missing)?;
    let grant = original_grant(db, &head.author, &t)?;
    validate(db, &t, &head.prompt)?;
    let entry = queue.items.remove(0);
    queue.paused = None;
    queue.save(db, &t.thread_id)?;
    let mut call = author_call(app, db, &grant);
    let receipt = call.follow_up(t, entry.prompt, entry.attachment_ids, entry.id)?;
    Ok((receipt, call.effect.ok_or_else(Error::internal)?))
}

// Terminal history and a safe paused checkpoint commit together. If the
// process dies before the next transaction, startup never guesses what ran.
pub(crate) fn settle(db: &Db, t: &Thread) -> Result<bool> {
    let mut uncertain = false;
    if let Some(mut s) = db.local::<Instruction>("steer", &t.thread_id)?
        && s.state.turn_id == t.turn_id
        && s.pending()
    {
        s.end(db, &t.thread_id, SteerStatus::Interrupted)?;
        uncertain = true;
    }
    let mut queue = Queue::get(db, &t.thread_id)?;
    if queue.items.is_empty() {
        return Ok(false);
    }
    queue.paused = Some(
        match t.status {
            Status::Completed if uncertain => "steer_interrupted",
            Status::Completed => "restart",
            Status::Failed => "failed",
            Status::Cancelled => "cancelled",
            _ => "interrupted",
        }
        .into(),
    );
    queue.save(db, &t.thread_id)?;
    Ok(t.status == Status::Completed && !uncertain)
}

// Called under the same database lock as completion, after its commit. No
// competing mutation can insert a turn between this one and the queue head.
pub(crate) fn advance(app: &Arc<App>, db: &Db, t: &Thread) {
    if app.shutdown.is_cancelled() {
        return;
    }
    let attempt = || -> Result<Effect> {
        let tx = db.conn.unchecked_transaction()?;
        let (_, effect) = dispatch(app, db, t.clone(), Queue::get(db, &t.thread_id)?)?;
        tx.commit()?;
        Ok(effect)
    };
    match attempt() {
        Ok(effect) => effect.run(app),
        Err(error) => {
            // The dequeue rolled back. The paused checkpoint remains safe
            // even if storage cannot accept a more specific reason.
            if let Ok(mut queue) = Queue::get(db, &t.thread_id) {
                queue.paused = Some(error.code.into());
                let _ = queue.save(db, &t.thread_id);
            }
        }
    }
}

impl Instruction {
    fn pending(&self) -> bool {
        matches!(
            self.state.status,
            SteerStatus::Pending | SteerStatus::Sending
        )
    }
    fn end(&mut self, db: &Db, thread: &str, status: SteerStatus) -> Result<()> {
        self.state.status = status;
        self.prompt = None;
        db.remember("steer", thread, self)
    }
}

// Incoming steering requests target just this worker's public turn. The
// provider-specific ID is bound later, inside the live adapter only.
pub(crate) struct Inbox {
    app: Arc<App>,
    thread_id: String,
    turn_id: String,
    project_id: String,
    changes: broadcast::Receiver<Change>,
    inspect: bool,
}

pub(crate) struct Delivery {
    pub id: String,
    pub prompt: String,
}

impl Inbox {
    pub fn new(app: &Arc<App>, t: &Thread) -> Self {
        Self {
            app: app.clone(),
            project_id: t.project_id.clone(),
            thread_id: t.thread_id.clone(),
            turn_id: t.turn_id.clone(),
            changes: app.bus.subscribe(),
            inspect: true,
        }
    }

    pub async fn next(&mut self) -> anyhow::Result<Delivery> {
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
            match self.changes.recv().await {
                Ok(Change::Project(id)) if id != self.project_id => continue,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => self.inspect = true,
                Err(broadcast::error::RecvError::Closed) => anyhow::bail!("Steering unavailable"),
            }
        }
    }

    fn claim(&self) -> Result<Option<Delivery>> {
        let db = self.app.lock()?;
        let Some(mut s) = db.local::<Instruction>("steer", &self.thread_id)? else {
            return Ok(None);
        };
        if s.state.turn_id != self.turn_id || s.state.status != SteerStatus::Pending {
            return Ok(None);
        }
        let t: Thread = db.get("thread", &self.thread_id)?;
        if t.turn_id != self.turn_id
            || t.status != Status::Running
            || self.app.shutdown.is_cancelled()
        {
            return Ok(None);
        }
        require_owner(&db, &t)?;
        let prompt = s.prompt.take().ok_or_else(Error::internal)?;
        if original_grant(&db, &s.author, &t).is_err() || validate(&db, &t, &prompt).is_err() {
            s.end(&db, &t.thread_id, SteerStatus::Rejected)?;
            self.app.notify(Change::Project(t.project_id));
            return Ok(None);
        }
        s.state.status = SteerStatus::Sending;
        db.remember("steer", &t.thread_id, &s)?;
        self.app.notify(Change::Project(t.project_id));
        Ok(Some(Delivery {
            id: s.state.steer_id,
            prompt,
        }))
    }
}

impl Delivery {
    pub fn resolve(&self, db: &Db, t: &Thread, accepted: bool, position: u64) -> Result<()> {
        let mut state: Instruction = db.local("steer", &t.thread_id)?.ok_or_else(stale_turn)?;
        if state.state.turn_id != t.turn_id
            || state.state.steer_id != self.id
            || state.state.status != SteerStatus::Sending
        {
            return Err(stale_turn());
        }
        if accepted {
            let item = Item {
                thread_id: t.thread_id.clone(),
                turn_id: t.turn_id.clone(),
                owner_id: t.owner_id.clone(),
                item_id: self.id.clone(),
                position,
                role: "user".into(),
                text: self.prompt.clone(),
                attachments: vec![],
            };
            db.put("item", &self.id, &item)?;
        }
        state.end(
            db,
            &t.thread_id,
            if accepted {
                SteerStatus::Applied
            } else {
                SteerStatus::Rejected
            },
        )
    }
}
