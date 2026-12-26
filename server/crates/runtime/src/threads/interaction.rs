//! Read a turn's signed history and route live answers to its execution owner.
//! The API dispatcher commits a response and its receipt before notifying clients.

mod history;
mod questions;

pub(crate) use history::{History, INTERACTION, finish};

use crate::{
    Change, accounts,
    commit::Pending,
    error::{Error, Result},
    threads::{queue, require_owner, set_status},
};
use miso_protocol::{
    Ack, AnswerQuestion, DismissQuestion, InteractionEvent, InteractionQuery, InteractionSnapshot,
    QuestionAnswer, Status, Turn,
};
use miso_store::kinds;

fn invalid() -> Error {
    Error::invalid("Invalid interaction")
}

fn stale_question() -> Error {
    Error::conflict("stale_question", "The question is no longer pending")
}

fn valid_text(text: &str, max_bytes: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max_bytes && !text.contains('\0')
}

impl super::Scope<'_> {
    pub(crate) fn interactions(&self, query: InteractionQuery) -> Result<InteractionSnapshot> {
        let thread = self.thread(&query.thread_id)?;
        let turn_id = query.turn_id.as_ref().unwrap_or(&thread.turn_id);
        let turn: Turn = self.db.read(kinds::TURN, turn_id)?;
        if turn.thread_id != thread.thread_id
            || turn.owner_id != thread.owner_id
            || turn.turn_id != *turn_id
        {
            return Err(Error::missing());
        }

        let pending = if thread.owner_id == self.db.id()
            && thread.turn_id == turn.turn_id
            && thread.status == Status::Waiting
        {
            questions::pending(self.db, &thread.thread_id, turn_id)?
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

    pub(crate) fn dismiss_question(&self, input: DismissQuestion) -> Result<Pending<Ack>> {
        self.resolve_question(&input.thread_id, &input.turn_id, input.question_id, None)
    }

    pub(crate) fn respond_question(&self, input: AnswerQuestion) -> Result<Pending<Ack>> {
        self.resolve_question(
            &input.thread_id,
            &input.turn_id,
            input.question_id,
            Some(input.answers),
        )
    }

    /// Only an explicit dismissal can omit answers. An empty submitted form
    /// still has to pass the same field checks as any other response.
    fn resolve_question(
        &self,
        thread_id: &str,
        turn_id: &str,
        question_id: String,
        mut answers: Option<Vec<QuestionAnswer>>,
    ) -> Result<Pending<Ack>> {
        let mut thread = self.thread(thread_id)?;
        require_owner(self.db, &thread)?;
        queue::scope(self.db, self.grant, &thread)?;
        if thread.turn_id != turn_id || thread.status != Status::Waiting {
            return Err(stale_question());
        }
        let question = questions::pending(self.db, thread_id, turn_id)?
            .filter(|question| question.question_id == question_id)
            .ok_or_else(stale_question)?;

        if let Some(answers) = &mut answers {
            // Public IDs are one-based positions. Provider field names stay
            // in the worker and never become client-supplied keys.
            if answers.len() != question.fields.len() {
                return Err(invalid());
            }
            answers.sort_by(|a, b| a.field_id.cmp(&b.field_id));
            if !questions::valid_answers(&question.fields, answers) {
                return Err(Error::invalid("Supply one valid answer for each field"));
            }
            if thread.agent != "fake"
                && !self
                    .db
                    .read_local(kinds::NATIVE_SESSION, thread_id)?
                    .unwrap_or(false)
            {
                let account = thread.account_id.as_deref().ok_or_else(Error::forbidden)?;
                let key = accounts::credential(self.db, account, &thread.agent)?;
                if !key.is_empty() && questions::answer_text(answers).contains(key.as_str()) {
                    return Err(invalid());
                }
            }
        }

        let mut turn = self.db.read(kinds::TURN, turn_id)?;
        if answers.is_none() {
            History::append(
                self.db,
                &turn,
                InteractionEvent::QuestionDismissed {
                    question_id: question_id.clone(),
                },
            )?;
        }
        questions::reply(self.db, turn_id, question_id, answers.unwrap_or_default())?;
        set_status(self.db, &mut thread, &mut turn, Status::Running)?;
        Ok(Pending::new(Ack { ok: true }).notify(Change::thread(&thread)))
    }
}
