//! Read a turn's signed history and route live answers to its execution owner.
//! The API dispatcher commits a response and its receipt before notifying clients.

mod history;
mod questions;

pub(crate) use history::{append, save, save_entries, validate};
pub(crate) use questions::pending;

use crate::{
    Change, accounts,
    commit::Pending,
    error::{Error, Result},
    threads::{queue, require_owner, set_status},
};
use miso_protocol::{
    Ack, AnswerQuestion, DismissQuestion, EntryContent, QuestionAnswer, QuestionState, Status,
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
    pub(crate) fn dismiss_question(
        &self,
        live: &crate::live::Registry,
        input: DismissQuestion,
    ) -> Result<Pending<Ack>> {
        self.resolve_question(
            live,
            &input.thread_id,
            &input.turn_id,
            input.question_id,
            None,
        )
    }

    pub(crate) fn respond_question(
        &self,
        live: &crate::live::Registry,
        input: AnswerQuestion,
    ) -> Result<Pending<Ack>> {
        self.resolve_question(
            live,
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
        live: &crate::live::Registry,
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
            let text = questions::answer_text(answers);
            if !live.accepts(&question_id, &text) {
                return Err(invalid());
            }
            if thread.agent != "fake" && !self.db.native_session(thread_id)?.unwrap_or(false) {
                let account = thread.account_id.as_deref().ok_or_else(Error::forbidden)?;
                let key = accounts::credential(self.db, account, &thread.agent)?;
                if !key.is_empty() && text.contains(key.as_str()) {
                    return Err(invalid());
                }
            }
        }

        let mut turn = self.db.get(kinds::TURN, turn_id)?;
        let state = if answers.is_some() {
            QuestionState::Answered
        } else {
            QuestionState::Dismissed
        };
        let answers = answers.unwrap_or_default();
        live.save(self.db, turn_id)?;
        append(
            self.db,
            &thread,
            question_id.clone(),
            EntryContent::Question {
                state,
                fields: question.fields,
                answers: answers.clone(),
            },
        )?;
        questions::reply(self.db, turn_id, question_id, answers)?;
        set_status(self.db, &mut thread, &mut turn, Status::Running)?;
        Ok(Pending::new(Ack { ok: true })
            .defer(crate::commit::Effect::CloseMessage(turn_id.into()))
            .notify(Change::thread(&thread)))
    }
}
