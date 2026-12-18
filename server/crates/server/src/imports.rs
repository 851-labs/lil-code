//! Owner-reviewed native history. Selection checks the project before and
//! after reading without the database lock. Only the approved text and its
//! provenance enter the signed history, in the caller's receipt transaction.

mod preview;
mod source;
mod transcript;

pub(crate) use source::{Draft, select};

use crate::{Change, Error, Result, api::Call, db::Db, threads::now, uid};
use lil_code_protocol::{
    Access, ImportOrigin, ImportSession, Item, Location, PreviewSession, SessionImported,
    SessionMessage, SessionPreview, SessionSource, Status, Thread, Turn,
};
use rusqlite::OptionalExtension;
use zeroize::Zeroizing;

fn format_error() -> Error {
    Error::invalid("Expected a complete, single supported session in JSONL format")
}

fn stale() -> Error {
    Error::conflict(
        "stale_preview",
        "The session or project changed. Review it again.",
    )
}

fn project_error() -> Error {
    Error::conflict(
        "project_mismatch",
        "Choose the trusted project that owns this session",
    )
}

impl Call<'_> {
    pub(crate) fn preview_session(&mut self, input: PreviewSession) -> Result<SessionPreview> {
        self.reviewed(&input.project_id)
    }

    pub(crate) fn import_session(&mut self, input: ImportSession) -> Result<SessionImported> {
        let SessionPreview {
            origin, messages, ..
        } = self.reviewed(&input.project_id)?;
        if !input.confirm_shared || origin.preview_digest != input.preview_digest {
            return Err(stale());
        }
        if let Some(thread_id) = existing_thread(self.db, &input.project_id, &origin)? {
            return Ok(SessionImported {
                thread_id,
                existing: true,
                origin,
            });
        }

        let thread = store_thread(self.db, input.project_id, &origin, messages)?;
        self.changed = Some(Change::Project(thread.project_id));
        Ok(SessionImported {
            thread_id: thread.thread_id,
            existing: false,
            origin,
        })
    }

    fn reviewed(&mut self, project_id: &str) -> Result<SessionPreview> {
        let draft = self.session.take().ok_or_else(Error::internal)?;
        let preview = draft.verify(self.db, project_id)?;
        // Compare inside SQLCipher, including credentials split across messages.
        // No account credential leaves the database.
        let joined = Zeroizing::new(
            preview
                .messages
                .iter()
                .map(|m| m.text.as_str())
                .collect::<String>(),
        );
        let contains_key: bool = self.db.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='account' AND id GLOB 'credential:*'
             AND body!='null' AND instr(?1,json_extract(body,'$.credential'))>0)",
            [joined.as_str()],
            |row| row.get(0),
        )?;
        if contains_key {
            return Err(Error::invalid(
                "Remove account credentials before importing this session",
            ));
        }
        Ok(preview)
    }
}

/// A new request ID or a second paired device can refer to the same source.
/// Never silently overwrite an earlier snapshot when the transcript grows.
fn existing_thread(db: &Db, project_id: &str, origin: &ImportOrigin) -> Result<Option<String>> {
    let stored: Option<String> = db
        .conn
        .query_row(
            "SELECT body FROM records WHERE kind='thread'
             AND json_extract(body,'$.projectId')=?1
             AND json_extract(body,'$.imported.fingerprint')=?2 LIMIT 1",
            [project_id, &origin.fingerprint],
            |row| row.get(0),
        )
        .optional()?;
    let Some(body) = stored else { return Ok(None) };
    let thread: Thread = serde_json::from_str(&body)?;
    if thread
        .imported
        .is_none_or(|v| v.preview_digest != origin.preview_digest)
    {
        return Err(Error::conflict(
            "session_changed",
            "An earlier version of this session has already been imported",
        ));
    }
    Ok(Some(thread.thread_id))
}

fn store_thread(
    db: &Db,
    project_id: String,
    origin: &ImportOrigin,
    mut messages: Vec<SessionMessage>,
) -> Result<Thread> {
    let title = messages
        .first()
        .and_then(|message| message.text.trim().lines().next())
        .ok_or_else(format_error)?
        .chars()
        .take(90)
        .collect();
    let thread_id = uid();
    let owner_id = db.id();

    // Insert children first. A peer paging through the record stream cannot
    // discover the thread before receiving all of its turns and messages.
    let turns = messages.chunk_by_mut(|_, next| next.role != "user");
    let mut last = None;
    for (number, turn) in (1..).zip(turns) {
        last = Some(store_turn(db, &thread_id, &owner_id, number, turn)?);
    }
    let last = last.ok_or_else(format_error)?;
    let thread = Thread {
        thread_id,
        project_id,
        owner_id,
        title,
        agent: match origin.source {
            SessionSource::Codex => "codex",
            SessionSource::Claude => "claude",
        }
        .into(),
        account_id: None,
        model: None,
        effort: None,
        origin: None,
        parent: None,
        location: Location::Local,
        base_commit: None,
        access: Access::Read,
        turn_id: last.turn_id,
        status: last.status,
        updated_at: now(),
        pinned: false,
        archived: false,
        imported: Some(origin.clone()),
        path: None,
    };
    db.put("thread", &thread.thread_id, &thread)?;
    Ok(thread)
}

/// Each turn starts at a user message. A prompt with no visible answer
/// remains interrupted, including when it precedes another user message.
fn store_turn(
    db: &Db,
    thread_id: &str,
    owner_id: &str,
    number: u64,
    messages: &mut [SessionMessage],
) -> Result<Turn> {
    let turn = Turn {
        thread_id: thread_id.into(),
        owner_id: owner_id.into(),
        turn_id: uid(),
        number,
        status: if messages.len() > 1 {
            Status::Completed
        } else {
            Status::Interrupted
        },
        error: None,
    };
    db.put("turn", &turn.turn_id, &turn)?;
    for (position, message) in (1..).zip(messages) {
        let item = Item {
            thread_id: thread_id.into(),
            owner_id: owner_id.into(),
            turn_id: turn.turn_id.clone(),
            item_id: uid(),
            role: std::mem::take(&mut message.role),
            text: std::mem::take(&mut message.text),
            position,
            attachments: vec![],
        };
        db.put("item", &item.item_id, &item)?;
    }
    Ok(turn)
}
