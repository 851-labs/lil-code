//! The same content checks apply to host writes, copied turns and peer records.
//! The store checks immutable identity, state transitions and per-turn limits.
use super::{invalid, questions, valid_text};
use crate::{db::Db, error::Result, threads::attachments};
use miso_protocol::{Entry, EntryContent, QuestionState, Role, Thread, ToolCall, ToolState};
use miso_store::kinds;

pub(crate) fn validate(entry: &Entry) -> Result<()> {
    attachments::validate_entry(entry)?;
    let valid = match &entry.kind {
        EntryContent::Message(m) => {
            !m.text.is_empty()
                && match m.role {
                    Role::User => m.phase.is_none() && m.text.len() <= 128 * 1024,
                    Role::Assistant => m.text.len() <= 32 * 1024,
                }
        }
        EntryContent::Plan { explanation, steps } => {
            explanation.as_ref().is_none_or(|s| s.len() <= 4096)
                && steps.len() <= 128
                && steps.iter().all(|step| valid_text(&step.step, 2048))
        }
        EntryContent::Question {
            state,
            fields,
            answers,
        } => {
            questions::valid_fields(fields)
                && serde_json::to_vec(fields)?.len() <= questions::MAX_FIELDS_BYTES
                && match state {
                    QuestionState::Dismissed => answers.is_empty(),
                    QuestionState::Answered => questions::valid_answers(fields, answers),
                }
        }
        EntryContent::Compaction { .. } => true,
        EntryContent::Tool {
            call,
            state,
            output,
        } => {
            let path_ok = |path: &Option<String>| {
                path.as_ref()
                    .is_none_or(|p| p.len() <= 1024 && !p.contains('\0'))
            };
            let valid_call = match call {
                ToolCall::Read { path } | ToolCall::List { path } => path_ok(path),
                ToolCall::Edit {
                    path,
                    added,
                    removed,
                    ..
                } => {
                    path_ok(path)
                        && added.is_some() == removed.is_some()
                        && (added.is_none() || *state == ToolState::Completed)
                        && added.is_none_or(|n| n <= 128 * 1024)
                        && removed.is_none_or(|n| n <= 256 * 1024)
                }
                ToolCall::Search { query, .. } => query
                    .as_ref()
                    .is_none_or(|s| s.len() <= 256 && !s.contains(['\r', '\n', '\0'])),
                ToolCall::Command { command, exit_code } => {
                    command
                        .as_ref()
                        .is_none_or(|s| s.len() <= 4096 && !s.contains(['\r', '\n', '\0']))
                        && (exit_code.is_none()
                            || matches!(state, ToolState::Completed | ToolState::Failed))
                }
                ToolCall::Other => true,
            };
            valid_call && output.as_ref().is_none_or(|s| s.len() <= 256 * 1024)
        }
    };
    if !valid_text(&entry.entry_id, 64) || !valid {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn save(db: &Db, entry: &Entry) -> Result<()> {
    save_entries(db, std::slice::from_ref(entry))
}

pub(crate) fn save_entries(db: &Db, entries: &[Entry]) -> Result<()> {
    for entry in entries {
        validate(entry)?;
    }
    db.save_entries(entries)
}

pub(crate) fn append(db: &Db, thread: &Thread, entry_id: String, kind: EntryContent) -> Result<()> {
    let position = match db.find(kinds::ENTRY, &entry_id)? {
        Some(old) => old.position,
        None => db.next_position(&thread.turn_id)?,
    };
    save(
        db,
        &Entry {
            thread_id: thread.thread_id.clone(),
            owner_id: thread.owner_id.clone(),
            turn_id: thread.turn_id.clone(),
            entry_id,
            position,
            kind,
        },
    )
}
