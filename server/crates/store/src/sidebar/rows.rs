//! Start from the sparse organization records. A thread can arrive on a
//! later replication page. Never return its ID until the thread is visible.

use super::order::Entry;
use crate::{Db, Result, SqlResult};
use rusqlite::Row;
use std::collections::HashMap;

fn entry(row: &Row<'_>) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: row.get(0)?,
        position: row.get(1)?,
    })
}

impl Db {
    pub(super) fn sections(&self) -> Result<Vec<(Entry, String)>> {
        let sql = "SELECT s.id, coalesce(o.position,0) AS position, s.name
                   FROM section s LEFT JOIN section_order o ON o.id=s.id
                   ORDER BY position, s.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        stmt.query_map([], |r| Ok((entry(r)?, r.get(2)?)))
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    pub(super) fn pins(&self) -> Result<Vec<Entry>> {
        // A simple pin from a filtered client has no explicit position.
        // The signed stamp gives every device the same fallback order.
        let sql = "SELECT p.id, coalesce(o.position,p.stamp) AS position
                   FROM pin p JOIN thread t ON t.id=p.id
                   LEFT JOIN pin_order o ON o.id=p.id
                   LEFT JOIN organization a ON a.id=p.id
                   WHERE p.pinned IS 1 AND a.archived IS NOT 1
                   ORDER BY position, p.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        stmt.query_map([], entry)
            .safe()?
            .collect::<rusqlite::Result<_>>()
            .safe()
    }

    pub(super) fn members(&self, section: Option<&str>) -> Result<HashMap<String, Vec<Entry>>> {
        let sql = "SELECT m.id, coalesce(o.position,m.stamp) AS position, m.section_id
                   FROM section_member m JOIN thread t ON t.id=m.id
                   LEFT JOIN organization a ON a.id=m.id
                   LEFT JOIN pin p ON p.id=m.id
                   LEFT JOIN member_order o ON o.id=m.id
                   WHERE (?1 IS NULL OR m.section_id=?1)
                     AND a.archived IS NOT 1 AND p.pinned IS NOT 1
                   ORDER BY position, m.id";
        let mut stmt = self.conn.prepare_cached(sql).safe()?;
        let mut rows = stmt.query([section]).safe()?;
        let mut groups = HashMap::<String, Vec<Entry>>::new();
        while let Some(row) = rows.next().safe()? {
            groups
                .entry(row.get(2).safe()?)
                .or_default()
                .push(entry(row).safe()?);
        }
        Ok(groups)
    }
}
