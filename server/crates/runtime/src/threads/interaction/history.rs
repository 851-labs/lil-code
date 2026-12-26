//! One bounded, signed record per turn. Local writes, forks and replicated
//! records replay the same validation rules before entering shared history.

use std::collections::BTreeSet;

use miso_protocol::{InteractionEvent, ToolOutcome, Turn};
use miso_store::kinds;
use serde::{Deserialize, Serialize};

use super::{invalid, questions, valid_text};
use crate::{
    db::Db,
    error::{Error, Result},
    worker::Sink,
};

pub(crate) const INTERACTION: kinds::Shared<History> = kinds::Shared::new(kinds::wire::INTERACTION);

const MAX_EVENTS: usize = 1024;
const MAX_HISTORY_BYTES: usize = 512 * 1024;
const MAX_OPEN_TOOLS: usize = 32;
const TOOL_END_BYTES: usize = 512;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct History {
    pub thread_id: String,
    pub turn_id: String,
    pub owner_id: String,
    pub(super) events: Vec<InteractionEvent>,
}

impl History {
    pub(super) fn load(db: &Db, turn: &Turn) -> Result<Self> {
        let history = match db.read(INTERACTION, &turn.turn_id) {
            Ok(history) => history,
            Err(error) if error.code == "not_found" => Self {
                thread_id: turn.thread_id.clone(),
                turn_id: turn.turn_id.clone(),
                owner_id: turn.owner_id.clone(),
                events: Vec::new(),
            },
            Err(error) => return Err(error),
        };
        if history.thread_id != turn.thread_id
            || history.turn_id != turn.turn_id
            || history.owner_id != turn.owner_id
        {
            return Err(Error::missing());
        }
        Ok(history)
    }

    pub(super) fn append(db: &Db, turn: &Turn, event: InteractionEvent) -> Result<()> {
        let mut history = Self::load(db, turn)?;
        history.events.push(event);
        history.validate()?;
        db.write(INTERACTION, &turn.turn_id, &history)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.events.len() > MAX_EVENTS {
            return Err(invalid());
        }
        // Reserve a final event for every running tool, even on worker loss.
        let open = self.open_tools()?.len();
        if self.events.len() + open > MAX_EVENTS
            || serde_json::to_vec(self)?.len() + open * TOOL_END_BYTES > MAX_HISTORY_BYTES
        {
            return Err(invalid());
        }
        Ok(())
    }

    fn open_tools(&self) -> Result<BTreeSet<&str>> {
        use InteractionEvent::*;

        let mut open = BTreeSet::new();
        // Tool and question IDs share one namespace within this turn.
        let mut seen = BTreeSet::new();
        for event in &self.events {
            let valid = match event {
                ToolStarted { tool_id, .. } => {
                    open.len() < MAX_OPEN_TOOLS
                        && valid_text(tool_id, 64)
                        && seen.insert(tool_id)
                        && open.insert(tool_id.as_str())
                }
                ToolUpdated { tool_id, .. } => open.contains(tool_id.as_str()),
                ToolEnded { tool_id, .. } => open.remove(tool_id.as_str()),
                PlanUpdated { explanation, steps } => {
                    explanation.as_ref().is_none_or(|text| text.len() <= 4096)
                        && steps.len() <= 128
                        && steps.iter().all(|step| valid_text(&step.step, 2048))
                }
                QuestionDismissed { question_id } => {
                    valid_text(question_id, 64) && seen.insert(question_id)
                }
                QuestionAnswered {
                    question_id,
                    fields,
                    answers,
                } => {
                    valid_text(question_id, 64)
                        && seen.insert(question_id)
                        && questions::valid_fields(fields)
                        && questions::valid_answers(fields, answers)
                }
            };
            if !valid {
                return Err(invalid());
            }
        }
        Ok(open)
    }
}

impl Sink {
    pub(crate) fn activity(&self, event: InteractionEvent) -> anyhow::Result<()> {
        self.change(|db, _, turn| History::append(db, turn, event))
            .map_err(|_| anyhow::anyhow!("Could not record activity"))
    }
}

/// Called in the same transaction as terminal status, including crash recovery.
pub(crate) fn finish(db: &Db, turn: &Turn) -> Result<()> {
    let mut history = History::load(db, turn)?;
    let open: Vec<_> = history
        .open_tools()?
        .into_iter()
        .map(str::to_owned)
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    for tool_id in open {
        history.events.push(InteractionEvent::ToolEnded {
            tool_id,
            outcome: ToolOutcome::Interrupted,
        });
    }
    db.write(INTERACTION, &turn.turn_id, &history)
}
