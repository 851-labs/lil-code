//! Read conversation history by owner, thread and turn. Individual views
//! bound the data returned to clients and to parent turns.

use crate::{Db, Error, Result, SqlResult};
use miso_protocol::{AttachmentRef, Entry, Thread, Turn};
use rusqlite::{OptionalExtension, params};

/// A bounded slice of one execution owner's conversation.
pub struct HistoryPage {
    /// Turns ordered from oldest to newest.
    pub turns: Vec<Turn>,
    /// Entries for those turns in conversation order.
    pub entries: Vec<Entry>,
    /// Exclusive turn number for the next older page, if any.
    pub before: Option<u64>,
}

const PAGE_BYTES: usize = 8 * 1024 * 1024;
const TURN_BYTES: usize = 20 * 1024 * 1024;

const TURN_PAGE: &str = "SELECT body FROM turn
    WHERE writer=?1 AND thread_id=?2 AND number<?3
      AND (?4 IS NULL OR (number>?4 AND status='completed'))
    ORDER BY number DESC LIMIT ?5";
const ENTRY_PAGE: &str = "SELECT body FROM entry
    WHERE writer=? AND thread_id=? AND turn_id=? ORDER BY position DESC";
const ATTACHMENT: &str = "SELECT metadata FROM attachment WHERE id=? AND writer=?";
const REFERENCES: &str = "SELECT file.metadata FROM thread t
    CROSS JOIN entry_attachment file ON file.writer=t.writer AND file.thread_id=t.thread_id
    CROSS JOIN turn v ON v.writer=t.writer AND v.id=file.turn_id AND v.thread_id=t.id
    WHERE t.account_id=?1 AND t.project_id=?2 AND file.attachment_id=?3";
const EXISTS: &str = "SELECT EXISTS(SELECT 1 FROM attachment WHERE id=?)";
const IMPORT: &str = "SELECT body FROM thread
    WHERE project_id=? AND fingerprint IS NOT NULL AND fingerprint=? ORDER BY id LIMIT 1";
const ASSISTANT: &str = "SELECT body FROM entry
    WHERE writer=? AND thread_id=? AND turn_id=? AND role='assistant' ORDER BY position";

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
        let mut query = self.conn.prepare(TURN_PAGE).safe()?;
        let mut entries = self.conn.prepare(ENTRY_PAGE).safe()?;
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
        let mut history = Vec::<Entry>::new();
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
            let mut values = entries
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
                let mut entry: Entry = serde_json::from_str(&body)?;
                // A peer can learn that a turn ended before its last tool
                // updates arrive. Keep the original signed records intact.
                if !turn.status.active() {
                    crate::entries::close(&mut entry);
                }
                slice.push(entry);
            }
            page.push(turn);
            history.append(&mut slice);
        }
        page.reverse();
        history.reverse();
        Ok(HistoryPage {
            turns: page,
            entries: history,
            before: next,
        })
    }

    /// Match the immutable upload, including its original writer. Metadata can
    /// arrive before or after the entry that refers to it.
    pub fn matches_attachment(&self, meta: &AttachmentRef) -> Result<bool> {
        let raw: Option<String> = self
            .conn
            .query_row(ATTACHMENT, [&meta.attachment_id, &meta.owner_id], |row| {
                row.get(0)
            })
            .optional()
            .safe()?;
        let Some(raw) = raw else { return Ok(false) };
        Ok(serde_json::from_str::<AttachmentRef>(&raw)? == *meta)
    }

    /// Check visibility through a complete thread, turn and entry. A replicated
    /// entry alone does not authorize access to the file it mentions.
    pub fn account_references_attachment(
        &self,
        account: &str,
        meta: &AttachmentRef,
    ) -> Result<bool> {
        // Start with this account's threads, then use entry_page to look up
        // each writer and thread ID instead of scanning every message.
        let mut query = self.conn.prepare(REFERENCES).safe()?;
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
        self.conn.query_row(EXISTS, [id], |row| row.get(0)).safe()
    }

    /// Find a prior import by project and source fingerprint.
    pub fn imported_thread(&self, project_id: &str, fingerprint: &str) -> Result<Option<Thread>> {
        let stored: Option<String> = self
            .conn
            .query_row(IMPORT, [project_id, fingerprint], |row| row.get(0))
            .optional()
            .safe()?;
        Ok(stored.map(|body| serde_json::from_str(&body)).transpose()?)
    }

    /// Return the assistant's text and whether it was truncated. Limit the
    /// query to this owner's current turn. Never load prompts or tool results.
    pub fn assistant_text(&self, thread: &Thread, max_bytes: usize) -> Result<(String, bool)> {
        let mut stmt = self.conn.prepare(ASSISTANT).safe()?;
        let mut rows = stmt
            .query([&thread.owner_id, &thread.thread_id, &thread.turn_id])
            .safe()?;
        let mut output = String::new();
        while let Some(row) = rows.next().safe()? {
            // SQLite string extraction can stop at an embedded NUL. Decode
            // the complete entry before applying the UTF-8 byte limit.
            let body: String = row.get(0).safe()?;
            let entry: Entry = serde_json::from_str(&body)?;
            let Some(message) = entry.message() else {
                continue;
            };
            let text = &message.text;
            let room = max_bytes - output.len();
            if text.len() > room {
                output.push_str(&text[..text.floor_char_boundary(room)]);
                return Ok((output, true));
            }
            output.push_str(text);
        }
        Ok((output, false))
    }
}

#[test]
fn history_and_imports_search_their_expression_indexes() {
    crate::assert_plan(TURN_PAGE, &["turn_page"]);
    crate::assert_plan(ENTRY_PAGE, &["entry_page"]);
    crate::assert_plan(ASSISTANT, &["entry_page"]);
    crate::assert_plan(IMPORT, &["thread_import"]);
}

#[test]
fn attachment_lookups_search_by_key_and_only_expand_the_matching_threads_entries() {
    let key = "sqlite_autoindex_record_1";
    crate::assert_plan(ATTACHMENT, &[key]);
    crate::assert_plan(EXISTS, &[key]);
    crate::assert_plan(REFERENCES, &[key, "entry_page", key]);
}
