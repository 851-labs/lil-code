//! Bound a page by complete turns and serialized size.

use super::Db;
use crate::error::{Error, Result};
use lil_code_protocol::{Item, Thread, Turn};
use rusqlite::params;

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
}
