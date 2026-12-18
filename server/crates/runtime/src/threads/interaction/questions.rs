//! Questions and unconsumed answers live only on the executing device.
//! A dismissal is recorded by the handler. A submitted answer enters shared
//! history only when the worker rechecks it and consumes the local reply.

use std::{collections::BTreeSet, time::Duration};

use lil_code_protocol::{InteractionEvent, Question, QuestionAnswer, QuestionField, Status};
use tokio::{sync::broadcast, time::timeout};
use zeroize::Zeroizing;

use super::{History, stale_question, valid_text};
use crate::{
    Change,
    db::Db,
    error::Result,
    now,
    threads::set_status,
    uid,
    worker::{Interrupted, Provider, Sink},
};

const MAX_WAIT_MS: u64 = 300_000;
const MAX_FIELDS_BYTES: usize = 64 * 1024;

// The private row is a JSON pair of the question ID and its ordered answers.
type Reply = (String, Vec<QuestionAnswer>);

pub(super) fn valid_fields(fields: &[QuestionField]) -> bool {
    (1..=3).contains(&fields.len())
        && fields.iter().enumerate().all(|(index, field)| {
            let mut labels = BTreeSet::new();
            field.field_id == (index + 1).to_string()
                && field.header.len() <= 256
                && valid_text(&field.question, 4096)
                && (field.allow_text || !field.options.is_empty())
                && field.options.len() <= 16
                && field.options.iter().all(|option| {
                    valid_text(&option.label, 512)
                        && option.description.len() <= 2048
                        && labels.insert(&option.label)
                })
        })
}

pub(super) fn valid_answers(fields: &[QuestionField], answers: &[QuestionAnswer]) -> bool {
    fields.len() == answers.len()
        && fields.iter().zip(answers).all(|(field, answer)| {
            field.field_id == answer.field_id
                && valid_text(&answer.value, 4096)
                && (field.allow_text
                    || field
                        .options
                        .iter()
                        .any(|option| option.label == answer.value))
        })
}

// A credential may be split across fields. Check both the current account at
// submission and the original turn credential before recording the reply.
pub(super) fn answer_text(answers: &[QuestionAnswer]) -> Zeroizing<String> {
    Zeroizing::new(answers.iter().map(|answer| answer.value.as_str()).collect())
}

pub(super) fn pending(db: &Db, thread_id: &str, turn_id: &str) -> Result<Option<Question>> {
    Ok(db
        .local::<Question>("question", turn_id)?
        .filter(|question| {
            question.thread_id == thread_id
                && question.turn_id == turn_id
                && question.expires_at > now()
        }))
}

pub(super) fn reply(
    db: &Db,
    turn_id: &str,
    question_id: String,
    answers: Vec<QuestionAnswer>,
) -> Result<()> {
    db.forget("question", turn_id)?;
    db.remember("answer", turn_id, &(question_id, answers))
}

impl Sink {
    pub(crate) async fn ask(
        self,
        fields: Vec<QuestionField>,
        wait_ms: Option<u64>,
        provider: &Provider,
    ) -> anyhow::Result<Option<Vec<QuestionAnswer>>> {
        let wait_ms = wait_ms.unwrap_or(MAX_WAIT_MS).min(MAX_WAIT_MS);
        if wait_ms == 0
            || !valid_fields(&fields)
            || serde_json::to_vec(&fields)?.len() > MAX_FIELDS_BYTES
        {
            return Ok(None);
        }
        let id = uid();
        let expires_at = now() + wait_ms;
        // Subscribe before publishing so an immediate answer cannot be lost.
        let events = self.app.bus.subscribe();
        self.change(|db, thread, turn| {
            if thread.status != Status::Running {
                return Err(stale_question());
            }
            let question = Question {
                thread_id: thread.thread_id.clone(),
                turn_id: thread.turn_id.clone(),
                question_id: id.clone(),
                fields: fields.clone(),
                expires_at,
            };
            db.remember("question", &thread.turn_id, &question)?;
            set_status(db, thread, turn, Status::Waiting)
        })
        .map_err(|_| Interrupted)?;

        let pending = Pending {
            sink: self,
            id,
            expires_at,
        };
        let reply = pending.wait(events, fields, provider);
        timeout(Duration::from_millis(wait_ms), reply)
            .await
            .unwrap_or(Ok(None))
    }
}

struct Pending {
    sink: Sink,
    id: String,
    expires_at: u64,
}

impl Pending {
    async fn wait(
        &self,
        mut events: broadcast::Receiver<Change>,
        fields: Vec<QuestionField>,
        provider: &Provider,
    ) -> anyhow::Result<Option<Vec<QuestionAnswer>>> {
        loop {
            // A notification (including lag) only prompts a fresh read.
            let _ = events.recv().await;
            if now() >= self.expires_at {
                return Ok(None);
            }
            let db = self.sink.app.lock().map_err(|_| Interrupted)?;
            let (thread, turn) = self.sink.current(&db).map_err(|_| Interrupted)?;
            match thread.status {
                Status::Waiting => continue,
                Status::Running => {}
                _ => return Err(Interrupted.into()),
            }
            let (id, answers) = db
                .local::<Reply>("answer", &turn.turn_id)
                .map_err(|_| Interrupted)?
                .ok_or(Interrupted)?;
            // Only question.dismiss can write the empty reply. The provider
            // receives no answers, just as on timeout.
            if id != self.id
                || answers.is_empty()
                || !valid_answers(&fields, &answers)
                || provider.contains_credential(&answer_text(&answers))
                || now() >= self.expires_at
            {
                return Ok(None);
            }

            let tx = db.transaction()?;
            db.forget("answer", &turn.turn_id)?;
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
            self.sink.app.notify(Change::Project(thread.project_id));
            return Ok(Some(answers));
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // A withdrawn or timed-out request can discard only its own prompt
        // and reply. A replacement question may already be visible.
        let _ = self.sink.change(|db, thread, turn| {
            if db
                .local::<Reply>("answer", &thread.turn_id)?
                .is_some_and(|(id, _)| id == self.id)
            {
                db.forget("answer", &thread.turn_id)?;
            }
            if thread.status == Status::Waiting
                && db
                    .local::<Question>("question", &thread.turn_id)?
                    .is_some_and(|question| question.question_id == self.id)
            {
                db.forget("question", &thread.turn_id)?;
                set_status(db, thread, turn, Status::Running)?;
            }
            Ok(())
        });
    }
}
