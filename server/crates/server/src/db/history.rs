//! Read conversation history by owner, thread and turn. Individual views
//! bound the data returned to clients and to parent turns.

use super::Db;
use crate::error::{Error, Result};
use lil_code_protocol::{AttachmentRef, Item, Thread, Turn};
use rusqlite::{OptionalExtension, params};

pub(crate) struct HistoryPage {
    pub turns: Vec<Turn>,
    pub items: Vec<Item>,
    pub before: Option<u64>,
}

const PAGE_BYTES: usize = 8 * 1024 * 1024;
const TURN_BYTES: usize = 20 * 1024 * 1024;

impl Db {
    /// Newest complete turns first in SQL, oldest first on the wire. Always
    /// include one turn even if that single turn consumes the whole budget.
    pub(crate) fn page(
        &self,
        thread: &Thread,
        before: Option<u64>,
        limit: usize,
    ) -> Result<HistoryPage> {
        let before = before.unwrap_or(u64::MAX).min(i64::MAX as u64) as i64;
        let mut query = self.conn.prepare(
            "SELECT body FROM records
             WHERE kind='turn' AND writer=? AND json_extract(body,'$.threadId')=?
               AND json_extract(body,'$.number')<?
             ORDER BY json_extract(body,'$.number') DESC LIMIT ?",
        )?;
        let mut items = self.conn.prepare(
            "SELECT body FROM records
             WHERE kind='item' AND writer=? AND json_extract(body,'$.threadId')=?
               AND json_extract(body,'$.turnId')=?
             ORDER BY json_extract(body,'$.position') DESC",
        )?;
        let mut rows = query.query(params![
            thread.owner_id,
            thread.thread_id,
            before,
            limit as i64 + 1
        ])?;
        let mut page = Vec::<Turn>::new();
        let mut history = Vec::<Item>::new();
        let mut bytes = 0usize;
        let mut next = None;
        'page: while let Some(row) = rows.next()? {
            let more = || page.last().map(|turn| turn.number);
            if page.len() == limit {
                next = more();
                break;
            }
            let body: String = row.get(0)?;
            let turn: Turn = serde_json::from_str(&body)?;
            bytes += body.len();
            let mut values =
                items.query(params![thread.owner_id, thread.thread_id, turn.turn_id])?;
            let mut slice = Vec::new();
            while let Some(value) = values.next()? {
                let body: String = value.get(0)?;
                bytes += body.len();
                if bytes > PAGE_BYTES && !page.is_empty() {
                    next = more();
                    break 'page;
                }
                if bytes > TURN_BYTES {
                    return Err(Error::invalid("Turn exceeds snapshot limit"));
                }
                slice.push(serde_json::from_str::<Item>(&body)?);
            }
            page.push(turn);
            history.append(&mut slice);
        }
        page.reverse();
        history.reverse();
        Ok(HistoryPage {
            turns: page,
            items: history,
            before: next,
        })
    }

    /// Match the immutable upload, including its original writer. Metadata can
    /// arrive before or after the item that refers to it.
    pub(crate) fn matches_attachment(&self, meta: &AttachmentRef) -> Result<bool> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT json_extract(body,'$.attachment') FROM records
                 WHERE kind='attachment' AND id=? AND writer=?",
                [&meta.attachment_id, &meta.owner_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(raw) = raw else { return Ok(false) };
        Ok(serde_json::from_str::<AttachmentRef>(&raw)? == *meta)
    }

    pub(crate) fn has_attachment(&self, id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM records WHERE kind='attachment' AND id=?)",
            [id],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn imported_thread(
        &self,
        project_id: &str,
        fingerprint: &str,
    ) -> Result<Option<Thread>> {
        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM records WHERE kind='thread'
                 AND json_extract(body,'$.projectId')=?1
                 AND json_extract(body,'$.imported.fingerprint')=?2 LIMIT 1",
                [project_id, fingerprint],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored.map(|body| serde_json::from_str(&body)).transpose()?)
    }

    /// Return the assistant's text and whether it was truncated. Limit the
    /// query to this owner's current turn. Never load prompts or tool results.
    pub(crate) fn assistant_text(
        &self,
        thread: &Thread,
        max_bytes: usize,
    ) -> Result<(String, bool)> {
        let mut stmt = self.conn.prepare(
            "SELECT body FROM records
             WHERE kind='item' AND writer=?1 AND json_extract(body,'$.threadId')=?2
             AND json_extract(body,'$.turnId')=?3 AND json_extract(body,'$.role')='assistant'
             ORDER BY json_extract(body,'$.position')",
        )?;
        let mut rows = stmt.query([&thread.owner_id, &thread.thread_id, &thread.turn_id])?;
        let mut output = String::new();
        while let Some(row) = rows.next()? {
            // SQLite string extraction can stop at an embedded NUL. Decode
            // the complete item before applying the UTF-8 byte limit.
            let body: String = row.get(0)?;
            let text = serde_json::from_str::<Item>(&body)?.text;
            let room = max_bytes - output.len();
            if text.len() > room {
                output.push_str(&text[..text.floor_char_boundary(room)]);
                return Ok((output, true));
            }
            output.push_str(&text);
        }
        Ok((output, false))
    }
}
