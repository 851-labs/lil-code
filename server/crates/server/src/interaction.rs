//! One bounded, signed activity log per turn. Provider handles, pending
//! questions and the one-shot answer mailbox never leave the executing peer.
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use lil_code_protocol::*;
use serde::{Deserialize, Serialize};
use tokio::time::timeout;
use zeroize::Zeroizing;

use crate::{
    Change, accounts,
    api::Call,
    db::Db,
    error::{Error, Result},
    threads::{now, require_owner, set_status},
    uid,
    worker::{Interrupted, Sink},
};

const MAX_EVENTS: usize = 1024;
const MAX_HISTORY: usize = 512 * 1024;
const MAX_OPEN: usize = 32;
const MAX_WAIT_MS: u64 = 300_000;

fn invalid() -> Error {
    Error::invalid("Invalid interaction")
}
fn stale() -> Error {
    Error::conflict("stale_question", "The question is no longer pending")
}
fn valid(s: &str, bytes: usize) -> bool {
    !s.trim().is_empty() && s.len() <= bytes && !s.contains('\0')
}
fn valid_fields(fields: &[QuestionField]) -> bool {
    (1..=3).contains(&fields.len())
        && fields.iter().enumerate().all(|(n, f)| {
            let mut seen = BTreeSet::new();
            f.field_id == (n + 1).to_string()
                && f.header.len() <= 256
                && valid(&f.question, 4096)
                && (f.allow_text || !f.options.is_empty())
                && f.options.len() <= 16
                && f.options.iter().all(|o| {
                    valid(&o.label, 512) && o.description.len() <= 2048 && seen.insert(&o.label)
                })
        })
}

fn valid_answers(fields: &[QuestionField], answers: &[QuestionAnswer]) -> bool {
    fields.len() == answers.len()
        && fields.iter().zip(answers).all(|(field, answer)| {
            field.field_id == answer.field_id
                && valid(&answer.value, 4096)
                && (field.allow_text
                    || field
                        .options
                        .iter()
                        .any(|option| option.label == answer.value))
        })
}

fn includes_key(answers: &[QuestionAnswer], key: &str) -> bool {
    !key.is_empty()
        && Zeroizing::new(answers.iter().map(|a| a.value.as_str()).collect::<String>())
            .contains(key)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct History {
    pub thread_id: String,
    pub turn_id: String,
    pub owner_id: String,
    events: Vec<InteractionEvent>,
}

impl History {
    fn load(db: &Db, turn: &Turn) -> Result<Self> {
        match db.get::<Self>("interaction", &turn.turn_id) {
            Ok(log)
                if log.thread_id == turn.thread_id
                    && log.turn_id == turn.turn_id
                    && log.owner_id == turn.owner_id =>
            {
                Ok(log)
            }
            Ok(_) => Err(Error::missing()),
            Err(e) if e.code == "not_found" => Ok(Self {
                thread_id: turn.thread_id.clone(),
                turn_id: turn.turn_id.clone(),
                owner_id: turn.owner_id.clone(),
                events: vec![],
            }),
            Err(e) => Err(e),
        }
    }

    /// Replay the same state machine for local writes and signed imports.
    fn open_tools(&self) -> Result<BTreeSet<&str>> {
        use InteractionEvent::*;
        let mut open = BTreeSet::new();
        let mut seen = BTreeSet::new();
        for event in &self.events {
            let ok = match event {
                ToolStarted { tool_id, .. } => {
                    open.len() < MAX_OPEN
                        && valid(tool_id, 64)
                        && seen.insert(tool_id)
                        && open.insert(tool_id.as_str())
                }
                ToolUpdated { tool_id, .. } => open.contains(tool_id.as_str()),
                ToolEnded { tool_id, .. } => open.remove(tool_id.as_str()),
                PlanUpdated { explanation, steps } => {
                    explanation.as_ref().is_none_or(|s| s.len() <= 4096)
                        && steps.len() <= 128
                        && steps.iter().all(|s| valid(&s.step, 2048))
                }
                QuestionDismissed { question_id } => {
                    valid(question_id, 64) && seen.insert(question_id)
                }
                QuestionAnswered {
                    question_id,
                    fields,
                    answers,
                } => {
                    valid(question_id, 64)
                        && seen.insert(question_id)
                        && valid_fields(fields)
                        && valid_answers(fields, answers)
                }
            };
            if !ok {
                return Err(invalid());
            }
        }
        Ok(open)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        // Leave space to finish every outstanding tool on worker loss.
        if self.events.len() > MAX_EVENTS {
            return Err(invalid());
        }
        let reserved = self.open_tools()?.len();
        if self.events.len() + reserved > MAX_EVENTS
            || serde_json::to_vec(self)?.len() + reserved * 512 > MAX_HISTORY
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn append(db: &Db, turn: &Turn, event: InteractionEvent) -> Result<()> {
        let mut log = Self::load(db, turn)?;
        log.events.push(event);
        log.validate()?;
        db.put("interaction", &turn.turn_id, &log)
    }
}

/// Called in the same transaction as terminal status, including crash recovery.
pub(crate) fn finish(db: &Db, turn: &Turn) -> Result<()> {
    let mut log = History::load(db, turn)?;
    let open: Vec<_> = log.open_tools()?.into_iter().map(str::to_owned).collect();
    if !open.is_empty() {
        log.events
            .extend(open.into_iter().map(|tool_id| InteractionEvent::ToolEnded {
                tool_id,
                outcome: ToolOutcome::Interrupted,
            }));
        db.put("interaction", &turn.turn_id, &log)?;
    }
    Ok(())
}

impl Call<'_> {
    pub(crate) fn interactions(&self, p: InteractionQuery) -> Result<InteractionSnapshot> {
        let thread = self.thread(&p.thread_id)?;
        let id = p.turn_id.as_ref().unwrap_or(&thread.turn_id);
        let turn: Turn = self.db.get("turn", id)?;
        if turn.thread_id != thread.thread_id
            || turn.owner_id != thread.owner_id
            || turn.turn_id != *id
        {
            return Err(Error::missing());
        }
        let pending = if thread.owner_id == self.db.id()
            && thread.turn_id == turn.turn_id
            && thread.status == Status::Waiting
        {
            self.db.local::<Question>("question", id)?.filter(|q| {
                q.thread_id == thread.thread_id && q.turn_id == turn.turn_id && q.expires_at > now()
            })
        } else {
            None
        };
        Ok(InteractionSnapshot {
            seq: self.db.revision()?,
            events: History::load(self.db, &turn)?.events,
            thread_id: turn.thread_id,
            owner_id: turn.owner_id,
            turn_id: turn.turn_id,
            pending,
        })
    }

    pub(crate) fn dismiss_question(&mut self, p: DismissQuestion) -> Result<Ack> {
        self.resolve_question(
            AnswerQuestion {
                request_id: p.request_id,
                thread_id: p.thread_id,
                turn_id: p.turn_id,
                question_id: p.question_id,
                answers: vec![],
            },
            true,
        )
    }
    pub(crate) fn respond_question(&mut self, p: AnswerQuestion) -> Result<Ack> {
        self.resolve_question(p, false)
    }
    fn resolve_question(&mut self, mut p: AnswerQuestion, dismiss: bool) -> Result<Ack> {
        let mut t = self.thread(&p.thread_id)?;
        require_owner(self.db, &t)?;
        crate::queue::scope(self.db, self.grant, &t)?;
        if t.turn_id != p.turn_id || t.status != Status::Waiting {
            return Err(stale());
        }
        let question = self
            .db
            .local::<Question>("question", &p.turn_id)?
            .ok_or_else(stale)?;
        if question.thread_id != p.thread_id
            || question.turn_id != p.turn_id
            || question.question_id != p.question_id
            || question.expires_at <= now()
        {
            return Err(stale());
        }
        // Public field IDs are one-based positions. Provider question IDs are
        // held in the worker and never used as keys in client-supplied JSON.
        if !dismiss && p.answers.len() != question.fields.len() {
            return Err(invalid());
        }
        p.answers.sort_by(|a, b| a.field_id.cmp(&b.field_id));
        if !dismiss && !valid_answers(&question.fields, &p.answers) {
            return Err(Error::invalid("Supply one valid answer for each field"));
        }
        if !dismiss && t.agent != "fake" {
            let account = t.account_id.as_deref().ok_or_else(Error::forbidden)?;
            let key = accounts::credential(self.db, account, &t.agent)?;
            if includes_key(&p.answers, &key) {
                return Err(invalid());
            }
        }
        let mut turn = self.db.get::<Turn>("turn", &p.turn_id)?;
        if dismiss {
            History::append(
                self.db,
                &turn,
                InteractionEvent::QuestionDismissed {
                    question_id: p.question_id.clone(),
                },
            )?;
        }
        self.db.conn.execute(
            "DELETE FROM private WHERE kind='question' AND id=?",
            [&p.turn_id],
        )?;
        self.db
            .remember("answer", &p.turn_id, &(p.question_id, p.answers))?;
        set_status(self.db, &mut t, &mut turn, Status::Running)?;
        self.changed = Some(Change::Project(t.project_id));
        Ok(Ack { ok: true })
    }
}

type Mailbox = (String, Vec<QuestionAnswer>);
struct Pending {
    sink: Sink,
    id: String,
}
impl Drop for Pending {
    fn drop(&mut self) {
        // Withdrawal, timeout and an aborted RPC must revoke both a visible
        // prompt and any response that has not reached the worker yet.
        let _ = self.sink.change(|db, t, turn| {
            if db
                .local::<Mailbox>("answer", &t.turn_id)?
                .is_some_and(|(id, _)| id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='answer' AND id=?",
                    [&t.turn_id],
                )?;
            }
            if t.status == Status::Waiting
                && db
                    .local::<Question>("question", &t.turn_id)?
                    .is_some_and(|q| q.question_id == self.id)
            {
                db.conn.execute(
                    "DELETE FROM private WHERE kind='question' AND id=?",
                    [&t.turn_id],
                )?;
                set_status(db, t, turn, Status::Running)?;
            }
            Ok(())
        });
    }
}

impl Sink {
    pub(crate) fn activity(&self, event: InteractionEvent) -> anyhow::Result<()> {
        self.change(|db, _, turn| History::append(db, turn, event))
            .map_err(|_| anyhow::anyhow!("Could not record activity"))
    }

    pub(crate) async fn ask(
        self,
        fields: Vec<QuestionField>,
        wait_ms: Option<u64>,
        key: Zeroizing<String>,
    ) -> anyhow::Result<Option<Vec<QuestionAnswer>>> {
        let wait = wait_ms.unwrap_or(MAX_WAIT_MS).min(MAX_WAIT_MS);
        if wait == 0 || !valid_fields(&fields) || serde_json::to_vec(&fields)?.len() > 64 * 1024 {
            return Ok(None);
        }
        let id = uid();
        let expires_at = now() + wait;
        let mut events = self.app.bus.subscribe();
        self.change(|db, t, turn| {
            if t.status != Status::Running {
                return Err(stale());
            }
            db.remember(
                "question",
                &t.turn_id,
                &Question {
                    thread_id: t.thread_id.clone(),
                    turn_id: t.turn_id.clone(),
                    question_id: id.clone(),
                    fields: fields.clone(),
                    expires_at,
                },
            )?;
            set_status(db, t, turn, Status::Waiting)
        })
        .map_err(|_| Interrupted)?;
        let guard = Pending { sink: self, id };
        let poll = async {
            loop {
                let _ = events.recv().await;
                if now() >= expires_at {
                    return Ok(None);
                }
                let db = guard.sink.app.lock().map_err(|_| Interrupted)?;
                let (t, turn) = guard.sink.current(&db).map_err(|_| Interrupted)?;
                if t.status == Status::Waiting {
                    continue;
                }
                if t.status != Status::Running {
                    return Err(Interrupted.into());
                }
                let (id, answers) = db
                    .local::<Mailbox>("answer", &turn.turn_id)
                    .map_err(|_| Interrupted)?
                    .ok_or(Interrupted)?;
                // Only question.dismiss can write the empty reply. The
                // provider receives no answers, just as on timeout.
                if id == guard.id && answers.is_empty() {
                    return Ok(None);
                }
                if id != guard.id
                    || !valid_answers(&fields, &answers)
                    || includes_key(&answers, &key)
                    || now() >= expires_at
                {
                    return Ok(None);
                }
                let tx = db.conn.unchecked_transaction()?;
                db.conn.execute(
                    "DELETE FROM private WHERE kind='answer' AND id=?",
                    [&turn.turn_id],
                )?;
                History::append(
                    &db,
                    &turn,
                    InteractionEvent::QuestionAnswered {
                        question_id: id,
                        fields,
                        answers: answers.clone(),
                    },
                )
                .map_err(|_| anyhow::anyhow!("Could not record answer"))?;
                tx.commit()?;
                guard.sink.app.notify(Change::Project(t.project_id));
                return Ok(Some(answers));
            }
        };
        timeout(Duration::from_millis(wait), poll)
            .await
            .unwrap_or(Ok(None))
    }
}

/// Native call IDs can contain private provider data. Only fresh local IDs,
/// an allowlisted tool category and a small set of progress states are public.
#[derive(Default)]
pub(crate) struct Tools(BTreeMap<String, (String, Option<ToolProgress>)>);
impl Tools {
    pub(crate) fn start(
        &mut self,
        sink: &Sink,
        native: &str,
        tool: ToolKind,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(valid(native, 512), "Invalid tool ID");
        self.end(sink, native, ToolOutcome::Interrupted)?;
        let tool_id = uid();
        self.0.insert(native.to_owned(), (tool_id.clone(), None));
        sink.activity(InteractionEvent::ToolStarted { tool_id, tool })
    }
    pub(crate) fn update(
        &mut self,
        sink: &Sink,
        native: &str,
        progress: ToolProgress,
    ) -> anyhow::Result<()> {
        if let Some((id, last)) = self.0.get_mut(native)
            && *last != Some(progress)
        {
            *last = Some(progress);
            sink.activity(InteractionEvent::ToolUpdated {
                tool_id: id.clone(),
                progress,
            })?;
        }
        Ok(())
    }
    pub(crate) fn end(
        &mut self,
        sink: &Sink,
        native: &str,
        outcome: ToolOutcome,
    ) -> anyhow::Result<()> {
        if let Some((tool_id, _)) = self.0.remove(native) {
            sink.activity(InteractionEvent::ToolEnded { tool_id, outcome })?;
        }
        Ok(())
    }
}
