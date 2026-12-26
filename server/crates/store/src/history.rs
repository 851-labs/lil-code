//! Read conversation history by owner, thread and turn. Individual views
//! bound the data returned to clients and to parent turns.

use crate::{Db, Error, Result, SqlResult, kinds};
use miso_protocol::{AttachmentRef, Item, Thread, Turn};
use rusqlite::{OptionalExtension, params};

/// A bounded slice of one execution owner's conversation.
pub struct HistoryPage {
    /// Turns ordered from oldest to newest.
    pub turns: Vec<Turn>,
    /// Items for those turns in conversation order.
    pub items: Vec<Item>,
    /// Exclusive turn number for the next older page, if any.
    pub before: Option<u64>,
}

const PAGE_BYTES: usize = 8 * 1024 * 1024;
const TURN_BYTES: usize = 20 * 1024 * 1024;

impl Db {
    /// Read a page of the visible history, regardless of the outcome.
    pub fn page(&self, thread: &Thread, before: Option<u64>, limit: usize) -> Result<HistoryPage> {
        self.read_history(thread, None, before.unwrap_or(u64::MAX), limit)
    }

    /// Filter before pagination so abandoned attempts and inherited turns
    /// cannot displace the conversation that the provider should see.
    pub fn completed_history(
        &self,
        thread: &Thread,
        after: u64,
        before: u64,
        limit: usize,
    ) -> Result<HistoryPage> {
        self.read_history(thread, Some(after), before, limit)
    }

    /// Newest turns first in SQL, oldest first on the wire. Always include
    /// one turn even if that single turn consumes the whole budget.
    fn read_history(
        &self,
        thread: &Thread,
        completed_after: Option<u64>,
        before: u64,
        limit: usize,
    ) -> Result<HistoryPage> {
        let bound = |n: u64| n.min(i64::MAX as u64) as i64;
        let before = bound(before);
        let completed_after = completed_after.map(bound);
        let mut query = self
            .conn
            .prepare(
                "SELECT body FROM records
                 WHERE kind='turn' AND writer=?1 AND json_extract(body,'$.threadId')=?2
                   AND json_extract(body,'$.number')<?3
                   AND (?4 IS NULL OR (json_extract(body,'$.number')>?4
                        AND json_extract(body,'$.status')='completed'))
                 ORDER BY json_extract(body,'$.number') DESC LIMIT ?5",
            )
            .safe()?;
        let mut items = self
            .conn
            .prepare(
                "SELECT body FROM records
                 WHERE kind='item' AND writer=? AND json_extract(body,'$.threadId')=?
                   AND json_extract(body,'$.turnId')=?
                 ORDER BY json_extract(body,'$.position') DESC",
            )
            .safe()?;
        let mut rows = query
            .query(params![
                thread.owner_id,
                thread.thread_id,
                before,
                completed_after,
                crate::fetch_limit(limit)?
            ])
            .safe()?;
        let mut page = Vec::<Turn>::new();
        let mut history = Vec::<Item>::new();
        let mut bytes = 0usize;
        let mut next = None;
        'page: while let Some(row) = rows.next().safe()? {
            let more = || page.last().map(|turn| turn.number);
            if page.len() == limit {
                next = more();
                break;
            }
            let body: String = row.get(0).safe()?;
            let turn: Turn = serde_json::from_str(&body)?;
            bytes += body.len();
            let mut values = items
                .query(params![thread.owner_id, thread.thread_id, turn.turn_id])
                .safe()?;
            let mut slice = Vec::new();
            while let Some(value) = values.next().safe()? {
                let body: String = value.get(0).safe()?;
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
    pub fn matches_attachment(&self, meta: &AttachmentRef) -> Result<bool> {
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT json_extract(body,'$.attachment') FROM records
                 WHERE kind=? AND id=? AND writer=?",
                [
                    kinds::ATTACHMENT.name(),
                    &meta.attachment_id,
                    &meta.owner_id,
                ],
                |row| row.get(0),
            )
            .optional()
            .safe()?;
        let Some(raw) = raw else { return Ok(false) };
        Ok(serde_json::from_str::<AttachmentRef>(&raw)? == *meta)
    }

    /// Check visibility through a complete thread, turn and item. A replicated
    /// item alone does not authorize access to the file it mentions.
    pub fn account_references_attachment(
        &self,
        account: &str,
        meta: &AttachmentRef,
    ) -> Result<bool> {
        // Start with this account's threads, then use item_page to look up
        // each writer and thread ID instead of scanning every message.
        let mut query = self
            .conn
            .prepare(
                "SELECT file.value FROM records AS thread
                 CROSS JOIN records AS item ON item.kind='item' AND item.writer=thread.writer
                      AND json_extract(item.body,'$.threadId')=json_extract(thread.body,'$.threadId')
                 JOIN records AS turn ON turn.kind='turn' AND turn.writer=thread.writer
                      AND turn.id=json_extract(item.body,'$.turnId')
                      AND json_extract(turn.body,'$.threadId')=thread.id
                 JOIN json_each(item.body,'$.attachments') AS file
                 WHERE thread.kind='thread' AND json_extract(thread.body,'$.accountId')=?1
                   AND json_extract(thread.body,'$.projectId')=?2
                   AND json_extract(file.value,'$.attachmentId')=?3",
            )
            .safe()?;
        let mut rows = query
            .query(params![account, meta.project_id, meta.attachment_id])
            .safe()?;
        while let Some(row) = rows.next().safe()? {
            let raw: String = row.get(0).safe()?;
            if serde_json::from_str::<AttachmentRef>(&raw)? == *meta {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Check whether the signed upload is already stored.
    pub fn has_attachment(&self, id: &str) -> Result<bool> {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM records WHERE kind=? AND id=?)",
                [kinds::ATTACHMENT.name(), id],
                |row| row.get(0),
            )
            .safe()
    }

    /// Find a prior import by project and source fingerprint.
    pub fn imported_thread(&self, project_id: &str, fingerprint: &str) -> Result<Option<Thread>> {
        let stored: Option<String> = self
            .conn
            .query_row(
                "SELECT body FROM records WHERE kind=?
                 AND json_extract(body,'$.projectId')=?
                 AND json_extract(body,'$.imported.fingerprint')=? LIMIT 1",
                [kinds::THREAD.name(), project_id, fingerprint],
                |row| row.get(0),
            )
            .optional()
            .safe()?;
        Ok(stored.map(|body| serde_json::from_str(&body)).transpose()?)
    }

    /// Return the assistant's text and whether it was truncated. Limit the
    /// query to this owner's current turn. Never load prompts or tool results.
    pub fn assistant_text(&self, thread: &Thread, max_bytes: usize) -> Result<(String, bool)> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT body FROM records
                 WHERE kind='item' AND writer=?1 AND json_extract(body,'$.threadId')=?2
                 AND json_extract(body,'$.turnId')=?3 AND json_extract(body,'$.role')='assistant'
                 ORDER BY json_extract(body,'$.position')",
            )
            .safe()?;
        let mut rows = stmt
            .query([&thread.owner_id, &thread.thread_id, &thread.turn_id])
            .safe()?;
        let mut output = String::new();
        while let Some(row) = rows.next().safe()? {
            // SQLite string extraction can stop at an embedded NUL. Decode
            // the complete item before applying the UTF-8 byte limit.
            let body: String = row.get(0).safe()?;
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
